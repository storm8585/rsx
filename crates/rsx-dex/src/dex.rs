use crate::binary::{decode_mutf8, read_u16, read_u32, read_uleb128};
use crate::bytecode::{CodeItem, decode_method_insns, decode_tries};
use crate::class_data::ClassData;
use crate::descriptor::{descriptor_to_java, parse_descriptor};
use crate::header::DexHeader;
use crate::tables::{ClassDefItem, FieldIdItem, MethodIdItem, ProtoId, opt_index};
use rsx_core::ir::{
    AnalysisState, BasicBlock, BlockId, ClassDef, ClassId, FieldDef, FieldId, MethodDef, MethodId,
    Modifiers, Program,
};
use rsx_core::{Result, RsxError};

#[derive(Debug)]
pub struct DexFile<'a> {
    data: &'a [u8],
    pub header: DexHeader,
}

impl<'a> DexFile<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        let header = DexHeader::parse(data)?;
        Ok(Self { data, header })
    }

    pub fn get_string(&self, idx: u32) -> Result<String> {
        if idx >= self.header.string_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("string index {idx} out of bounds"),
            });
        }
        let id_off = self.header.string_ids_off as usize + (idx as usize) * 4;
        let data_off = read_u32(self.data, id_off)? as usize;
        let (utf16_len, str_start) = read_uleb128(self.data, data_off)?;
        let slice = self
            .data
            .get(str_start..)
            .ok_or_else(|| RsxError::InvalidDex {
                reason: format!("string data out of bounds at {str_start:#x}"),
            })?;
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Ok(decode_mutf8(&slice[..end], utf16_len as usize))
    }

    pub fn get_type_name(&self, idx: u32) -> Result<String> {
        if idx >= self.header.type_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("type index {idx} out of bounds"),
            });
        }
        let off = self.header.type_ids_off as usize + (idx as usize) * 4;
        let descriptor_idx = read_u32(self.data, off)?;
        self.get_string(descriptor_idx)
    }

    pub fn proto(&self, idx: u32) -> Result<ProtoId> {
        if idx >= self.header.proto_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("proto index {idx} out of bounds"),
            });
        }
        let off = self.header.proto_ids_off as usize + (idx as usize) * 12;
        Ok(ProtoId {
            shorty_idx: read_u32(self.data, off)?,
            return_type_idx: read_u32(self.data, off + 4)?,
            parameters_off: read_u32(self.data, off + 8)?,
        })
    }

    pub fn field(&self, idx: u32) -> Result<FieldIdItem> {
        if idx >= self.header.field_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("field index {idx} out of bounds"),
            });
        }
        let off = self.header.field_ids_off as usize + (idx as usize) * 8;
        Ok(FieldIdItem {
            class_idx: read_u16(self.data, off)?,
            type_idx: read_u16(self.data, off + 2)?,
            name_idx: read_u32(self.data, off + 4)?,
        })
    }

    pub fn method(&self, idx: u32) -> Result<MethodIdItem> {
        if idx >= self.header.method_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("method index {idx} out of bounds"),
            });
        }
        let off = self.header.method_ids_off as usize + (idx as usize) * 8;
        Ok(MethodIdItem {
            class_idx: read_u16(self.data, off)?,
            proto_idx: read_u16(self.data, off + 2)?,
            name_idx: read_u32(self.data, off + 4)?,
        })
    }

    pub fn class_def(&self, idx: u32) -> Result<ClassDefItem> {
        if idx >= self.header.class_defs_size {
            return Err(RsxError::InvalidDex {
                reason: format!("class_def index {idx} out of bounds"),
            });
        }
        let off = self.header.class_defs_off as usize + (idx as usize) * 32;
        Ok(ClassDefItem {
            class_idx: read_u32(self.data, off)?,
            access_flags: read_u32(self.data, off + 4)?,
            superclass_idx: opt_index(read_u32(self.data, off + 8)?),
            interfaces_off: read_u32(self.data, off + 12)?,
            source_file_idx: opt_index(read_u32(self.data, off + 16)?),
            annotations_off: read_u32(self.data, off + 20)?,
            class_data_off: read_u32(self.data, off + 24)?,
            static_values_off: read_u32(self.data, off + 28)?,
        })
    }

    pub fn class_defs(&self) -> impl Iterator<Item = Result<ClassDefItem>> + '_ {
        (0..self.header.class_defs_size).map(|i| self.class_def(i))
    }

    pub fn class_data(&self, offset: u32) -> Result<ClassData> {
        ClassData::parse(self.data, offset)
    }

    pub fn type_list(&self, offset: u32) -> Result<Vec<u16>> {
        if offset == 0 {
            return Ok(Vec::new());
        }
        let base = offset as usize;
        let count = read_u32(self.data, base)? as usize;
        let list_start = base + 4;
        let byte_len = count.checked_mul(2).ok_or_else(|| RsxError::InvalidDex {
            reason: "type_list size overflow".into(),
        })?;
        if list_start.saturating_add(byte_len) > self.data.len() {
            return Err(RsxError::InvalidDex {
                reason: format!("type_list at {offset:#x} exceeds buffer"),
            });
        }
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(read_u16(self.data, list_start + i * 2)?);
        }
        Ok(out)
    }

    pub fn method_signature(&self, idx: u32) -> Result<String> {
        let m = self.method(idx)?;
        let owner = descriptor_to_java(&self.get_type_name(m.class_idx as u32)?);
        let name = self.get_string(m.name_idx)?;
        let proto = self.proto(m.proto_idx as u32)?;
        let ret = descriptor_to_java(&self.get_type_name(proto.return_type_idx)?);
        let param_indices = self.type_list(proto.parameters_off)?;
        let mut params = Vec::with_capacity(param_indices.len());
        for ti in param_indices {
            params.push(descriptor_to_java(&self.get_type_name(ti as u32)?));
        }
        Ok(format!("{owner}.{name}({}): {ret}", params.join(", ")))
    }

    pub fn load_program(&self) -> Result<Program> {
        let mut program = Program::new();
        for i in 0..self.header.class_defs_size {
            let item = self.class_def(i)?;
            let full_name = descriptor_to_java(&self.get_type_name(item.class_idx)?);
            let modifiers = Modifiers::from_bits_truncate(item.access_flags);
            let mut cls = ClassDef::new(ClassId(i), full_name, modifiers);

            if let Some(super_idx) = item.superclass_idx {
                cls.super_class = Some(descriptor_to_java(&self.get_type_name(super_idx)?));
            }
            if let Some(sf_idx) = item.source_file_idx {
                cls.source_file = Some(self.get_string(sf_idx)?);
            }
            for iface_idx in self.type_list(item.interfaces_off)? {
                cls.interfaces
                    .push(descriptor_to_java(&self.get_type_name(iface_idx as u32)?));
            }

            let data = self.class_data(item.class_data_off)?;
            for ef in data.static_fields.iter().chain(data.instance_fields.iter()) {
                let f = self.field(ef.field_idx)?;
                let ty = parse_descriptor(&self.get_type_name(f.type_idx as u32)?);
                cls.fields.push(FieldDef {
                    id: FieldId(ef.field_idx),
                    name: self.get_string(f.name_idx)?,
                    ty,
                    modifiers: Modifiers::from_bits_truncate(ef.access_flags),
                    init: None,
                });
            }

            for em in data
                .direct_methods
                .iter()
                .chain(data.virtual_methods.iter())
            {
                let m = self.method(em.method_idx)?;
                let name = self.get_string(m.name_idx)?;
                let proto = self.proto(m.proto_idx as u32)?;
                let ret = parse_descriptor(&self.get_type_name(proto.return_type_idx)?);
                let param_indices = self.type_list(proto.parameters_off)?;
                let mut param_types = Vec::with_capacity(param_indices.len());
                for ti in param_indices {
                    param_types.push(parse_descriptor(&self.get_type_name(ti as u32)?));
                }

                let mut method = MethodDef::new(
                    MethodId(em.method_idx),
                    name.clone(),
                    Modifiers::from_bits_truncate(em.access_flags),
                );
                if method.modifiers.is_native() {
                    let params_str: Vec<String> =
                        param_types.iter().map(ToString::to_string).collect();
                    method.signature =
                        format!("{}.{name}({}): {ret}", cls.full_name, params_str.join(", "));
                }
                method.return_type = ret;
                method.param_types = param_types;
                if em.code_off != 0 {
                    let code = CodeItem::parse(self.data, em.code_off)?;
                    method.reg_count = code.registers_size;
                    method.in_regs = code.ins_size;
                    method.tries = decode_tries(self, self.data, &code)?;
                    let insns = decode_method_insns(self, self.data, em.code_off)?;
                    let mut block = BasicBlock::new(BlockId(0), 0);
                    block.insns = insns;
                    method.blocks.push(block);
                    method.entry = Some(BlockId(0));
                    method.state = AnalysisState::Parsed;
                }
                cls.methods.push(method);
            }

            program.add_class(cls);
        }
        Ok(program)
    }

    pub fn version_str(&self) -> String {
        String::from_utf8_lossy(&self.header.version).into_owned()
    }
}
