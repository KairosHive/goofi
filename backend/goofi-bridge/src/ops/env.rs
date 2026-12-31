//! goofi's Python environments as ops: each is one call of [`goofi_build::python`], which does
//! the work. They are the machine's and no patch's: [`run`] answers an op here with no goofi
//! running, and a running goofi reads its node library again after one that changed an
//! environment.

use goofi_build::python;
use goofi_supervisor::layout::PythonEnv;
use serde_json::{json, Value};

use super::{op, EffectOp, NoArgs, Op};
use crate::{AppState, Caller};

op!(List, "env list", 0, NoArgs,
    "goofi's Python environments: `expressions`, where param expressions are evaluated, and `nodes`, where the child of a Python node runs. Each is where its variable says (`GOOFI_ENV_EXPRESSIONS`, `GOOFI_ENV_NODES`), else in goofi's runtime. A start writes each place into its variable, for every child of goofi.",
    "{envs: [ENV]} — ENV is {name, path, variable, python, made}: `python` is the interpreter version the environment is made on, `made` whether it is there");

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
    "ENV, as `env list` shows it afterwards");

op!(Wipe, "env wipe", 1, EnvArgs,
    "Remove an environment whole, with no goofi running: a goofi that runs uses its environments. `env create`, the next build of a checkout or the next start of an installed goofi makes it again.",
    "ENV, as `env list` shows it afterwards");

op!(Install, "env install", 2, InstallArgs {
    pub env: String,
    pub packages: Vec<String>,
},
    "Install packages into an environment, each as pip names one: `scipy`, `torch>=2.6`. A node that lacked one becomes available.",
    "ENV, as `env list` shows it afterwards");

op!(Update, "env update", 2, UpdateArgs {
    pub env: String,
    #[serde(default)]
    pub packages: Vec<String>,
},
    "Bring packages of an environment to the newest version that their requirements allow: the packages named, or with none every package the environment is made to hold.",
    "ENV, as `env list` shows it afterwards");

/// `act` on the environment `name`, answered as `env list` shows it afterwards.
fn on(name: &str, act: impl FnOnce(PythonEnv) -> Result<(), String>) -> Result<Value, String> {
    let env = PythonEnv::named(name)?;
    act(env).map(|()| python::describe(env))
}

/// A wipe is for a shell with no goofi running: the interpreter and each node's child run from
/// an environment, and a file in use stops a removal half way. Not in `python::wipe`: a start
/// makes an environment again through it while that goofi runs.
fn wipe(a: EnvArgs) -> Result<Value, String> {
    on(&a.env, |env| match goofi_supervisor::session::sessions().is_empty() {
        true => python::wipe(env),
        false => Err(format!("a running goofi uses its environments: stop it, then run `goofi env wipe {}`", env.name())),
    })
}

/// Each op is its call, with a goofi running or with none. A running goofi then reads its
/// node library again where `$changes`: which Python nodes load is what the environment holds.
macro_rules! stateless {
    ($($op:ident, $changes:literal, $run:expr;)*) => {
        $(impl EffectOp for $op {
            fn run(state: &AppState, a: <$op as Op>::Args, caller: &Caller) -> Result<Value, String> {
                let done = ($run)(a)?;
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
    List, false, |_: NoArgs| Ok::<_, String>(json!({ "envs": PythonEnv::ALL.map(python::describe) }));
    Packages, false, |a: PackagesArgs| PythonEnv::named(&a.env).and_then(|env| python::packages(env, a.outdated)).map(|held| json!({ "packages": held }));
    Create, true, |a: EnvArgs| on(&a.env, python::create);
    Wipe, false, wipe;
    Install, true, |a: InstallArgs| on(&a.env, |env| python::install(env, &a.packages, false));
    Update, true, |a: UpdateArgs| on(&a.env, |env| python::update(env, &a.packages));
}
