pub mod registry;

use crate::error::Result;
use crate::ir::class::ClassNode;
use crate::ir::method::MethodNode;
use crate::ir::root::RootIr;
use tracing::{info, instrument, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassLevel {
    Root,
    Class,
    Method,
}

pub trait DecompilePass: Send + Sync {
    fn name(&self) -> &str;
    fn level(&self) -> PassLevel;

    fn run_on_root(&self, _root: &mut RootIr) -> Result<()> {
        Ok(())
    }

    fn run_on_class(&self, _class: &mut ClassNode) -> Result<bool> {
        Ok(true)
    }

    fn run_on_method(&self, _method: &mut MethodNode) -> Result<()> {
        Ok(())
    }
}

pub struct PassManager {
    passes: Vec<Box<dyn DecompilePass>>,
}

impl PassManager {
    pub fn new() -> Self {
        Self { passes: Vec::new() }
    }

    pub fn add<P: DecompilePass + 'static>(&mut self, pass: P) -> &mut Self {
        self.passes.push(Box::new(pass));
        self
    }

    #[instrument(skip_all, name = "pass_pipeline")]
    pub fn run_all(&self, root: &mut RootIr) -> Result<()> {
        for pass in &self.passes {
            info!(pass = pass.name(), "running pass");

            match pass.level() {
                PassLevel::Root => {
                    pass.run_on_root(root)?;
                }
                PassLevel::Class | PassLevel::Method => {
                    for class in &mut root.classes {
                        self.run_on_class_tree(pass.as_ref(), class);
                    }
                }
            }
        }
        Ok(())
    }

    fn run_on_class_tree(&self, pass: &dyn DecompilePass, class: &mut ClassNode) {
        let should_continue = match pass.run_on_class(class) {
            Ok(cont) => cont,
            Err(e) => {
                warn!(
                    pass = pass.name(),
                    class = %class.full_name,
                    error = %e,
                    "pass failed on class"
                );
                return;
            }
        };

        if !should_continue {
            return;
        }

        if pass.level() == PassLevel::Method {
            for method in &mut class.methods {
                if let Err(e) = pass.run_on_method(method) {
                    warn!(
                        pass = pass.name(),
                        method = %method.name,
                        error = %e,
                        "pass failed on method"
                    );
                }
            }
        }

        for inner in &mut class.inner_classes {
            self.run_on_class_tree(pass, inner);
        }
    }

    pub fn pass_count(&self) -> usize {
        self.passes.len()
    }

    pub fn list_passes(&self) -> Vec<&str> {
        self.passes.iter().map(|p| p.name()).collect()
    }
}

impl Default for PassManager {
    fn default() -> Self {
        Self::new()
    }
}
