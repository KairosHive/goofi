//! goofi's Python environments: where each is, what it holds, and the making, filling and wiping
//! of one. They are the machine's and no patch's: [`run`] answers an op here with no goofi
//! running, and a running goofi reads its node library again after one that changed an
//! environment.

use goofi_build::python;
use goofi_supervisor::layout::{self, PythonEnv};
use serde_json::{json, Value};

use super::{op, EffectOp, NoArgs, Op};
use crate::{AppState, Caller};

op!(List, "env list", 0, NoArgs,
    "goofi's Python environments: `expressions`, where param expressions are evaluated, and `nodes`, where the child of a Python node runs. Each is where its variable says (`GOOFI_ENV_EXPRESSIONS`, `GOOFI_ENV_NODES`), else in goofi's runtime. A start writes each place into its variable, for every child of goofi.",
    "{envs: [{name, path, variable, python, made}]} — `python` is the interpreter version the environment is made on, `made` whether it is there");

op!(Packages, "env packages", 1, PackagesArgs {
    pub env: String,
    #[serde(default)]
    pub outdated: bool,
},
    "What an environment holds. With `outdated`, only the packages that have a newer version, each with that version: this asks the package index.",
    "{packages: [{name, version, latest_version?}]}");

op!(Create, "env create", 1, EnvArgs {
    pub env: String,
},
    "Make an environment from nothing, or complete one: its interpreter, what goofi needs in it, and for `nodes` the packages that the node bundles name. What is missing comes from the network.",
    "{env, path}");

op!(Wipe, "env wipe", 1, EnvArgs,
    "Remove an environment whole, with no goofi running: a goofi that runs uses its environments. `env create`, the next build of a checkout or the next start of an installed goofi makes it again.",
    "{env, path}");

op!(Install, "env install", 2, InstallArgs {
    pub env: String,
    pub packages: Vec<String>,
},
    "Install packages into an environment, each as pip names one: `scipy`, `torch>=2.6`. A node that lacked one becomes available.",
    "{env, packages}");

op!(Update, "env update", 2, UpdateArgs {
    pub env: String,
    #[serde(default)]
    pub packages: Vec<String>,
},
    "Bring packages of an environment to the newest version that their requirements allow: the packages named, or with none every package the environment is made to hold.",
    "{env, packages}");

fn named(env: &str) -> Result<PythonEnv, String> {
    PythonEnv::named(env).ok_or_else(|| format!("no environment `{env}`: there is {}", PythonEnv::ALL.map(PythonEnv::name).join(" and ")))
}

fn place(env: PythonEnv) -> Value {
    json!({ "env": env.name(), "path": layout::runtime().python(env) })
}

fn list(_: NoArgs) -> Result<Value, String> {
    let runtime = layout::runtime();
    let envs: Vec<Value> = PythonEnv::ALL
        .into_iter()
        .map(|env| {
            let path = runtime.python(env);
            json!({ "name": env.name(), "path": path, "variable": env.variable(), "python": python::pin(env), "made": layout::venv_python(&path).is_some() })
        })
        .collect();
    Ok(json!({ "envs": envs }))
}

fn packages(a: PackagesArgs) -> Result<Value, String> {
    Ok(json!({ "packages": python::packages(named(&a.env)?, a.outdated)? }))
}

fn create(a: EnvArgs) -> Result<Value, String> {
    let env = named(&a.env)?;
    python::create(env).map(|_| place(env))
}

fn wipe(a: EnvArgs) -> Result<Value, String> {
    let env = named(&a.env)?;
    // The interpreter and each node's child run from it, and a file in use stops a removal half way.
    if !goofi_supervisor::session::sessions().is_empty() {
        return Err(format!("a running goofi uses its environments: stop it, then run `goofi env wipe {}`", env.name()));
    }
    python::wipe(env).map(|()| place(env))
}

fn install(a: InstallArgs) -> Result<Value, String> {
    let env = named(&a.env)?;
    if a.packages.is_empty() {
        return Err("env install: name at least one package".into());
    }
    python::install(env, &a.packages, false).map(|()| json!({ "env": env.name(), "packages": a.packages }))
}

fn update(a: UpdateArgs) -> Result<Value, String> {
    let env = named(&a.env)?;
    python::update(env, &a.packages).map(|()| json!({ "env": env.name(), "packages": a.packages }))
}

/// Each op is its function, with a goofi running or with none. A running goofi then reads its
/// node library again where `$changes`: which Python nodes load is what the environment holds.
macro_rules! stateless {
    ($($op:ident => $run:ident, $changes:literal;)*) => {
        $(impl EffectOp for $op {
            fn run(state: &AppState, a: <$op as Op>::Args, caller: &Caller) -> Result<Value, String> {
                let done = $run(a)?;
                if $changes {
                    <super::library::Refresh as EffectOp>::run(state, NoArgs {}, caller)?;
                }
                Ok(done)
            }
        })*

        /// Run the `env` op `name` in this process: `None` for an op of another group.
        pub fn run(name: &str, args: Value) -> Option<Result<Value, String>> {
            $(if name == <$op as Op>::NAME {
                return Some(serde_json::from_value(args).map_err(|e| format!("{name}: {e}")).and_then($run));
            })*
            None
        }
    };
}

stateless! {
    List => list, false;
    Packages => packages, false;
    Create => create, true;
    Wipe => wipe, false;
    Install => install, true;
    Update => update, true;
}
