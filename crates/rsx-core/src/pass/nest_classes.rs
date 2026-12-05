use crate::error::Result;
use crate::ir::{ClassDef, Program};
use crate::pass::{Pass, PassScope};
use std::collections::HashMap;

pub struct NestClassesPass;

impl Pass for NestClassesPass {
    fn name(&self) -> &str {
        "nest-classes"
    }

    fn scope(&self) -> PassScope {
        PassScope::Program
    }

    fn run_program(&self, program: &mut Program) -> Result<()> {
        let mut by_name: HashMap<String, usize> = HashMap::with_capacity(program.classes.len());
        for (i, cls) in program.classes.iter().enumerate() {
            by_name.insert(cls.full_name.clone(), i);
        }

        let mut children_map: HashMap<usize, Vec<ClassDef>> = HashMap::new();
        let mut keep = Vec::with_capacity(program.classes.len());
        let all = std::mem::take(&mut program.classes);

        for cls in all {
            if let Some((outer, _)) = cls.full_name.rsplit_once('$')
                && let Some(&parent_idx) = by_name.get(outer)
            {
                children_map.entry(parent_idx).or_default().push(cls);
                continue;
            }
            keep.push((by_name[&cls.full_name], cls));
        }

        for (orig_idx, mut cls) in keep {
            if let Some(mut nested) = children_map.remove(&orig_idx) {
                for inner in &mut nested {
                    inner.enclosing = Some(cls.id);
                    if let Some((_, short)) = inner.short_name.rsplit_once('$')
                        && !short.is_empty()
                    {
                        inner.short_name = short.to_string();
                    }
                }
                cls.nested.extend(nested);
            }
            program.classes.push(cls);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ClassId, Modifiers};

    #[test]
    fn nests_inner_class_under_outer() {
        let mut prog = Program::new();
        prog.add_class(ClassDef::new(
            ClassId(0),
            "com.example.Outer".into(),
            Modifiers::PUBLIC,
        ));
        prog.add_class(ClassDef::new(
            ClassId(1),
            "com.example.Outer$Inner".into(),
            Modifiers::PUBLIC | Modifiers::STATIC,
        ));
        prog.add_class(ClassDef::new(
            ClassId(2),
            "com.example.Missing$Orphan".into(),
            Modifiers::PUBLIC,
        ));

        NestClassesPass.run_program(&mut prog).unwrap();
        assert_eq!(prog.classes.len(), 2);
        assert_eq!(prog.classes[0].nested.len(), 1);
        assert_eq!(prog.classes[0].nested[0].short_name, "Inner");
        assert_eq!(prog.classes[1].full_name, "com.example.Missing$Orphan");
    }
}
