pub struct SourceWriter {
    buf: String,
    indent_level: u32,
    indent_str: String,
    newline_pending: bool,
}

impl SourceWriter {
    pub fn new() -> Self {
        Self {
            buf: String::with_capacity(4096),
            indent_level: 0,
            indent_str: "\t".to_string(),
            newline_pending: false,
        }
    }

    pub fn indent(&mut self) -> &mut Self {
        self.indent_level += 1;
        self
    }

    pub fn dedent(&mut self) -> &mut Self {
        self.indent_level = self.indent_level.saturating_sub(1);
        self
    }

    pub fn write(&mut self, text: &str) -> &mut Self {
        if self.newline_pending {
            self.buf.push('\n');
            for _ in 0..self.indent_level {
                self.buf.push_str(&self.indent_str);
            }
            self.newline_pending = false;
        }
        self.buf.push_str(text);
        self
    }

    pub fn newline(&mut self) -> &mut Self {
        self.newline_pending = true;
        self
    }

    pub fn writeln(&mut self, text: &str) -> &mut Self {
        self.write(text);
        self.newline()
    }

    pub fn blank_line(&mut self) -> &mut Self {
        self.buf.push('\n');
        self.newline_pending = true;
        self
    }

    pub fn open_block(&mut self) -> &mut Self {
        self.write(" {");
        self.newline();
        self.indent()
    }

    pub fn close_block(&mut self) -> &mut Self {
        self.dedent();
        self.writeln("}")
    }

    pub fn finish(self) -> String {
        self.buf
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

impl Default for SourceWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Write for SourceWriter {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.write(s);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_class() {
        let mut w = SourceWriter::new();
        w.writeln("package com.example;");
        w.blank_line();
        w.write("public class Hello");
        w.open_block();
        w.write("public static void main(String[] args)");
        w.open_block();
        w.writeln("System.out.println(\"Hello RSX\");");
        w.close_block();
        w.close_block();

        let code = w.finish();
        assert!(code.contains("public class Hello {"));
        assert!(code.contains("\tpublic static void main"));
        assert!(code.contains("\t\tSystem.out.println"));
    }
}
