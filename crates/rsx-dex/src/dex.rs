use crate::annotations::{parse_field_signature, parse_method_signature, read_class_signatures};
use crate::binary::{decode_mutf8, read_u16, read_u32, read_uleb128};
use crate::bytecode::{CodeItem, decode_code_item_insns, decode_tries};
use crate::class_data::ClassData;
use crate::descriptor::{descriptor_to_java, parse_descriptor};
use crate::header::DexHeader;
use crate::tables::{ClassDefItem, FieldIdItem, MethodIdItem, ProtoId, opt_index};
use rayon::prelude::*;
use rsx_core::ir::{
    AnalysisState, BasicBlock, BlockId, ClassDef, ClassId, FieldDef, FieldId, MethodDef, MethodId,
    Modifiers, Program, ValueType,
};
use rsx_core::{Result, RsxError};
use std::sync::OnceLock;

#[derive(Debug)]
struct DexCache {
    strings: Vec<OnceLock<String>>,
    java_types: Vec<OnceLock<String>>,
    value_types: Vec<OnceLock<ValueType>>,
    method_sigs: Vec<OnceLock<String>>,
}

impl DexCache {
    fn new(header: &DexHeader, data_len: usize) -> Self {
        let alloc = |count: u32, elem_bytes: usize| -> usize {
            let n = count as usize;
            if n.saturating_mul(elem_bytes) <= data_len {
                n
            } else {
                0
            }
        };
        let str_n = alloc(header.string_ids_size, 4);
        let type_n = alloc(header.type_ids_size, 4);
        let method_n = alloc(header.method_ids_size, 8);
        Self {
            strings: (0..str_n).map(|_| OnceLock::new()).collect(),
            java_types: (0..type_n).map(|_| OnceLock::new()).collect(),
            value_types: (0..type_n).map(|_| OnceLock::new()).collect(),
            method_sigs: (0..method_n).map(|_| OnceLock::new()).collect(),
        }
    }
}

fn get_or_init_fallible<T, F>(slot: &OnceLock<T>, init: F) -> Result<&T>
where
    F: FnOnce() -> Result<T>,
{
    if let Some(val) = slot.get() {
        return Ok(val);
    }
    let val = init()?;
    Ok(slot.get_or_init(|| val))
}

#[derive(Debug)]
pub struct DexFile<'a> {
    data: &'a [u8],
    pub header: DexHeader,
    cache: OnceLock<DexCache>,
}

impl<'a> DexFile<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        let header = DexHeader::parse(data)?;
        Ok(Self {
            data,
            header,
            cache: OnceLock::new(),
        })
    }

    fn cache(&self) -> &DexCache {
        self.cache
            .get_or_init(|| DexCache::new(&self.header, self.data.len()))
    }

    fn decode_string_raw(&self, idx: u32) -> Result<String> {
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

    pub fn get_string_ref(&self, idx: u32) -> Result<&str> {
        if let Some(slot) = self.cache().strings.get(idx as usize) {
            return get_or_init_fallible(slot, || self.decode_string_raw(idx)).map(String::as_str);
        }
        Err(RsxError::InvalidDex {
            reason: format!("string index {idx} out of bounds"),
        })
    }

    pub fn get_string(&self, idx: u32) -> Result<String> {
        if let Some(slot) = self.cache().strings.get(idx as usize) {
            return get_or_init_fallible(slot, || self.decode_string_raw(idx)).cloned();
        }
        self.decode_string_raw(idx)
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

    fn get_type_descriptor_ref(&self, idx: u32) -> Result<&str> {
        if idx >= self.header.type_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("type index {idx} out of bounds"),
            });
        }
        let off = self.header.type_ids_off as usize + (idx as usize) * 4;
        let descriptor_idx = read_u32(self.data, off)?;
        self.get_string_ref(descriptor_idx)
    }

    pub fn get_java_type(&self, idx: u32) -> Result<String> {
        if let Some(slot) = self.cache().java_types.get(idx as usize) {
            return get_or_init_fallible(slot, || {
                Ok(descriptor_to_java(self.get_type_descriptor_ref(idx)?))
            })
            .cloned();
        }
        Ok(descriptor_to_java(&self.get_type_name(idx)?))
    }

    pub fn get_value_type(&self, idx: u32) -> Result<ValueType> {
        if let Some(slot) = self.cache().value_types.get(idx as usize) {
            return get_or_init_fallible(slot, || {
                Ok(parse_descriptor(self.get_type_descriptor_ref(idx)?))
            })
            .cloned();
        }
        Ok(parse_descriptor(&self.get_type_name(idx)?))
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

    fn decode_method_signature_raw(&self, idx: u32) -> Result<String> {
        let m = self.method(idx)?;
        let owner = self.get_java_type(m.class_idx as u32)?;
        let name = self.get_string_ref(m.name_idx)?;
        let proto = self.proto(m.proto_idx as u32)?;
        let ret = self.get_java_type(proto.return_type_idx)?;
        let param_indices = self.type_list(proto.parameters_off)?;
        let mut params = Vec::with_capacity(param_indices.len());
        for ti in param_indices {
            params.push(self.get_java_type(ti as u32)?);
        }
        Ok(format!("{owner}.{name}({}): {ret}", params.join(", ")))
    }

    pub fn method_signature(&self, idx: u32) -> Result<String> {
        if let Some(slot) = self.cache().method_sigs.get(idx as usize) {
            return get_or_init_fallible(slot, || self.decode_method_signature_raw(idx)).cloned();
        }
        self.decode_method_signature_raw(idx)
    }

    pub fn load_program(&self) -> Result<Program> {
        let classes: Vec<ClassDef> = (0..self.header.class_defs_size)
            .into_par_iter()
            .map(|i| self.load_class(i))
            .collect::<Result<Vec<_>>>()?;

        let mut program = Program::new();
        program.classes = classes;
        Ok(program)
    }

    fn load_class(&self, i: u32) -> Result<ClassDef> {
        let item = self.class_def(i)?;
        let full_name = self.get_java_type(item.class_idx)?;
        let modifiers = Modifiers::from_bits_truncate(item.access_flags);
        let mut cls = ClassDef::new(ClassId(i), full_name, modifiers);

        if let Some(super_idx) = item.superclass_idx {
            cls.super_class = Some(self.get_java_type(super_idx)?);
        }
        if let Some(sf_idx) = item.source_file_idx {
            cls.source_file = Some(self.get_string(sf_idx)?);
        }
        for iface_idx in self.type_list(item.interfaces_off)? {
            cls.interfaces.push(self.get_java_type(iface_idx as u32)?);
        }

        let sigs = read_class_signatures(self, self.data, item.annotations_off);
        let data = self.class_data(item.class_data_off)?;
        cls.fields
            .reserve(data.static_fields.len() + data.instance_fields.len());
        for ef in data.static_fields.iter().chain(data.instance_fields.iter()) {
            let f = self.field(ef.field_idx)?;
            let mut ty = self.get_value_type(f.type_idx as u32)?;
            if let Some(gen_sig) = sigs.fields.get(&ef.field_idx)
                && let Some(gen_ty) = parse_field_signature(gen_sig)
            {
                ty = gen_ty;
            }
            cls.fields.push(FieldDef {
                id: FieldId(ef.field_idx),
                name: self.get_string(f.name_idx)?,
                ty,
                modifiers: Modifiers::from_bits_truncate(ef.access_flags),
                init: None,
            });
        }

        cls.methods
            .reserve(data.direct_methods.len() + data.virtual_methods.len());
        for em in data
            .direct_methods
            .iter()
            .chain(data.virtual_methods.iter())
        {
            let m = self.method(em.method_idx)?;
            let name = self.get_string(m.name_idx)?;
            let proto = self.proto(m.proto_idx as u32)?;
            let mut ret = self.get_value_type(proto.return_type_idx)?;
            let param_indices = self.type_list(proto.parameters_off)?;
            let mut param_types = Vec::with_capacity(param_indices.len());
            for ti in param_indices {
                param_types.push(self.get_value_type(ti as u32)?);
            }
            if let Some(gen_sig) = sigs.methods.get(&em.method_idx)
                && let Some((gen_params, gen_ret)) = parse_method_signature(gen_sig)
            {
                if gen_params.len() == param_types.len() {
                    param_types = gen_params;
                }
                ret = gen_ret;
            }

            let mut method = MethodDef::new(
                MethodId(em.method_idx),
                name.clone(),
                Modifiers::from_bits_truncate(em.access_flags),
            );
            if method.modifiers.is_native() {
                let params_str: Vec<String> = param_types.iter().map(ToString::to_string).collect();
                method.signature =
                    format!("{}.{name}({}): {ret}", cls.full_name, params_str.join(", "));
            }
            method.return_type = ret;
            method.param_types = param_types;
            if em.code_off != 0 {
                let code = CodeItem::parse(self.data, em.code_off)?;
                method.reg_count = code.registers_size;
                method.in_regs = code.ins_size;
                if code.debug_info_off != 0 {
                    method.param_names = self.decode_debug_param_names(code.debug_info_off);
                }
                method.tries = decode_tries(self, self.data, &code)?;
                let insns = decode_code_item_insns(self, self.data, &code)?;
                let mut block = BasicBlock::new(BlockId(0), 0);
                block.insns = insns;
                method.blocks.push(block);
                method.entry = Some(BlockId(0));
                method.state = AnalysisState::Parsed;
            }
            cls.methods.push(method);
        }

        Ok(cls)
    }

    pub fn version_str(&self) -> String {
        String::from_utf8_lossy(&self.header.version).into_owned()
    }

    fn decode_debug_param_names(&self, debug_off: u32) -> Vec<Option<String>> {
        let mut cur = debug_off as usize;
        let Ok((_, next)) = read_uleb128(self.data, cur) else {
            return Vec::new();
        };
        let Ok((params_size, next)) = read_uleb128(self.data, next) else {
            return Vec::new();
        };
        cur = next;
        let count = (params_size as usize).min(256);
        let mut names = Vec::with_capacity(count);
        for _ in 0..count {
            let Ok((idx_p1, next)) = read_uleb128(self.data, cur) else {
                break;
            };
            cur = next;
            if idx_p1 == 0 {
                names.push(None);
            } else {
                names.push(self.get_string(idx_p1 - 1).ok());
            }
        }
        names
    }
}
