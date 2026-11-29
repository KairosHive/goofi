//! The signal engine behind the seam: one runtime per node on the shared per-node runtime, told
//! its whole desired state at every settle, and the library of the async tiers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use goofi_core::node::{Body, DrainWaker, Engine, GraphView, Isolation, IsolationCell, LibraryEntry, NodeFile, NodeManifest, ParamGroups, Read, Scanned, Status, Uid};
use goofi_runtime::{Handle, HostExecutor, Plane, Shared};

/// A [`goofi_sdk::node::NodeFactory`] shared with the node's own thread, which is where the build happens.
type SharedFactory = Arc<dyn Fn(&ParamGroups) -> Box<dyn goofi_sdk::node::Node> + Send + Sync>;

/// A registered type: its manifest, its tier cell and how an instance is built.
pub(crate) struct DynType {
    manifest: &'static NodeManifest,
    isolation: &'static IsolationCell,
    factory: SharedFactory,
}

pub struct SignalEngine {
    /// What every port of this engine and its nodes is built against.
    hub: Arc<goofi_transport::Hub>,
    /// What service names are scoped by — handed down from the graph, whose resolver inputs it is.
    instance: String,
    time: Arc<goofi_supervisor::timing::Time>,
    shared: Arc<Shared>,
    hosts: HashMap<Uid, Handle>,
    /// A node was born since the last settle, and owes its runtime a first desired state.
    dirty: bool,
    dyn_types: HashMap<&'static str, DynType>,
}

impl SignalEngine {
    pub fn new(hub: Arc<goofi_transport::Hub>, instance: String, time: Arc<goofi_supervisor::timing::Time>, waker: Arc<DrainWaker>) -> SignalEngine {
        SignalEngine {
            shared: Arc::new(Shared::new(waker)),
            hub,
            instance,
            time,
            hosts: HashMap::new(),
            dirty: false,
            dyn_types: HashMap::new(),
        }
    }

    /// Register a type; `manifest` leaks, once per type. A name another type held is REPLACED,
    /// because a rescan re-registers what it finds — answered as `true`.
    pub fn register_dyn_type(
        &mut self,
        manifest: &'static NodeManifest,
        factory: goofi_sdk::node::NodeFactory,
        isolation: &'static IsolationCell,
    ) -> bool {
        let name = manifest.type_name;
        self.dyn_types.insert(name, DynType { manifest, isolation, factory: Arc::from(factory) }).is_some()
    }

    /// A Python node on the tier its imports allow, and a Rust node that names `goofi_sdk::signal`,
    /// in this process or in a child.
    fn load(&mut self, file: &NodeFile, read: &Read) -> Result<(bool, Isolation), String> {
        let manifest = goofi_core::node::manifest_of(&file.type_name, &read.intro)?;
        let (factory, tier) = match &read.body {
            Body::Python { source, interpreter } => {
                goofi_runtime::python::catalog::factory(self.hub.clone(), manifest, source.clone(), interpreter.clone(), read.intro.gil_safe)
            }
            Body::Rust { artifact, host } => goofi_runtime::hosted::factory(self.hub.clone(), artifact.clone(), host.clone(), manifest)?,
            body => return Err(format!("the signal engine runs Python and Rust nodes, not {}", body.language())),
        };
        Ok((self.register_dyn_type(manifest, factory, tier), tier.get()))
    }

    /// The params as this engine counts them: the author's, then the universal `common` group.
    fn decls_of(manifest: &'static NodeManifest) -> Vec<goofi_core::node::ParamDecl> {
        manifest.params.iter().copied().chain(goofi_runtime::common_decls(manifest)).collect()
    }
}

impl Engine for SignalEngine {
    fn id(&self) -> &'static str {
        "signal"
    }

    fn dirty(&self) -> bool {
        self.dirty || self.shared.replan.load(Ordering::Acquire)
    }

    /// The latest scan is the answer: a file that does not load displaces a stale registration.
    fn register(&mut self, file: &NodeFile, read: &Read) -> Scanned {
        match self.load(file, read) {
            Ok((replaced, isolation)) => Scanned::Registered { isolation, replaced },
            Err(reason) => Scanned::Unavailable(reason),
        }
    }

    fn remove_type(&mut self, type_name: &str) -> bool {
        self.dyn_types.remove(type_name).is_some()
    }

    fn library(&self) -> Vec<LibraryEntry> {
        self.dyn_types
            .values()
            .map(|dt| LibraryEntry { manifest: dt.manifest, isolation: dt.isolation })
            .collect()
    }

    fn insert(&mut self, uid: Uid, type_name: &str, generation: u64, params: &ParamGroups) -> Option<String> {
        let Some(dt) = self.dyn_types.get(type_name) else {
            return Some(format!("no node type `{type_name}` in the signal library"));
        };
        let (manifest, factory) = (dt.manifest, dt.factory.clone());
        let decls = Self::decls_of(manifest);
        let atomics: Arc<[AtomicU64]> = goofi_runtime::cells_of(params, &decls).into();
        let spawn = goofi_runtime::Spawn {
            engine: "signal",
            uid,
            base: goofi_transport::service_base(&self.instance, uid, generation),
            manifest,
            decls: decls.clone(),
            params: atomics,
            time: self.time.clone(),
        };
        let params = params.clone();
        let make = move || {
            let build: goofi_runtime::NodeBuild = Box::new(move |p| factory(p));
            HostExecutor::new(manifest, decls, build, &params)
        };
        match goofi_runtime::spawn(&self.hub, spawn, self.shared.clone(), make) {
            Ok(handle) => {
                self.hosts.insert(uid, handle);
                self.dirty = true;
                None
            }
            Err(e) => Some(e),
        }
    }

    fn remove(&mut self, uid: Uid) {
        // Dropping the handle halts the thread without waiting: it may be inside a long
        // `process()`, and every caller holds the graph mutex.
        self.hosts.remove(&uid);
    }

    fn settle(&mut self, view: &GraphView<'_>, changed: &[Uid]) {
        self.dirty = false;
        self.shared.replan.store(false, Ordering::Release);
        let plane = Plane { kind: None, planned: &|_| false };
        for uid in changed {
            let (Some(handle), Some(nv)) = (self.hosts.get(uid), view.nodes.get(uid)) else { continue };
            let decls = Self::decls_of(nv.manifest);
            handle.send_if_changed(goofi_runtime::desired_of(view, *uid, nv, &decls, &plane));
        }
    }

    fn drain(&mut self, apply: &mut dyn FnMut(Uid, Status)) {
        self.shared.drain(&mut Vec::new(), &|u, born| self.hosts.get(&u).is_some_and(|h| h.born() == born), apply);
    }

    fn request(&mut self, uid: Uid, request: goofi_core::node::Request) {
        if let Some(handle) = self.hosts.get(&uid) {
            handle.request(request);
        }
    }

    /// Every node born after computes from the new origin.
    fn set_evaluator(&mut self, evaluator: Arc<dyn goofi_core::node::ExprEvaluator>) {
        *self.shared.evaluator.lock() = Some(evaluator);
    }

    /// The `common` scheduling group: signal semantics, added to every signal node.
    fn universal_decls(&self, manifest: &'static NodeManifest) -> Vec<goofi_core::node::ParamDecl> {
        goofi_runtime::common_decls(manifest).to_vec()
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    /// Stop every node and WAIT for each to release its shared memory — a ceiling, because only a
    /// process about to EXIT has no "a moment later".
    fn shutdown(&mut self) {
        goofi_runtime::stop_all(self.hosts.values());
        self.hosts.clear();
    }
}
