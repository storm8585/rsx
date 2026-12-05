pub mod block_splitter;
pub mod dom_tree;
pub mod expr_fold;
pub mod extract_field_init;
pub mod nest_classes;
pub mod region;
pub mod registry;
pub mod ssa;
pub mod type_infer;

use crate::error::Result;
use crate::ir::class::ClassDef;
use crate::ir::method::{AnalysisState, MethodDef};
use crate::ir::root::Program;
use rayon::prelude::*;
use tracing::{info, instrument, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassScope {
    Program,
    Class,
    Method,
}

pub trait Pass: Send + Sync {
    fn name(&self) -> &str;
    fn scope(&self) -> PassScope;

    fn run_program(&self, _program: &mut Program) -> Result<()> {
        Ok(())
    }

    fn run_class(&self, _class: &mut ClassDef) -> Result<bool> {
        Ok(true)
    }

    fn run_method(&self, _method: &mut MethodDef) -> Result<()> {
        Ok(())
    }
}

pub struct Pipeline {
    passes: Vec<Box<dyn Pass>>,
}

impl Pipeline {
    pub fn new() -> Self {
        Self { passes: Vec::new() }
    }

    pub fn add<P: Pass + 'static>(&mut self, pass: P) -> &mut Self {
        self.passes.push(Box::new(pass));
        self
    }

    #[instrument(skip_all, name = "pipeline")]
    pub fn run(&self, program: &mut Program) -> Result<()> {
        for pass in &self.passes {
            info!(pass = pass.name(), "running pass");

            match pass.scope() {
                PassScope::Program => {
                    pass.run_program(program)?;
                }
                PassScope::Class | PassScope::Method => {
                    self.run_classes(&mut program.classes);
                }
            }
        }
        Ok(())
    }

    pub fn run_classes(&self, classes: &mut [ClassDef]) {
        for pass in &self.passes {
            if pass.scope() == PassScope::Program {
                continue;
            }
            classes.par_iter_mut().for_each(|class| {
                self.run_class_tree(pass.as_ref(), class);
            });
        }
    }

    fn run_class_tree(&self, pass: &dyn Pass, class: &mut ClassDef) {
        let should_continue = match pass.run_class(class) {
            Ok(cont) => cont,
            Err(e) => {
                warn!(pass = pass.name(), class = %class.full_name, error = %e, "pass failed");
                return;
            }
        };

        if !should_continue {
            return;
        }

        if pass.scope() == PassScope::Method {
            for method in &mut class.methods {
                if let Err(e) = pass.run_method(method) {
                    warn!(pass = pass.name(), method = %method.name, error = %e, "pass failed");
                    method.state = AnalysisState::Failed(e.to_string());
                }
            }
        }

        for nested in &mut class.nested {
            self.run_class_tree(pass, nested);
        }
    }

    pub fn len(&self) -> usize {
        self.passes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.passes.is_empty()
    }
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}
