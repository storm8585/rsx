use super::Pipeline;
use super::block_splitter::BlockSplitterPass;
use super::dom_tree::DomTreePass;
use super::expr_fold::ExprFoldPass;
use super::extract_field_init::ExtractFieldInitPass;
use super::nest_classes::NestClassesPass;
use super::region::RegionPass;
use super::ssa::SsaPass;
use super::type_infer::TypeInferPass;

pub fn method_pipeline() -> Pipeline {
    let mut pipeline = Pipeline::new();
    pipeline.add(BlockSplitterPass);
    pipeline.add(DomTreePass);
    pipeline.add(SsaPass);
    pipeline.add(TypeInferPass);
    pipeline.add(ExprFoldPass);
    pipeline.add(ExtractFieldInitPass);
    pipeline.add(RegionPass);
    pipeline
}

pub fn default_pipeline() -> Pipeline {
    let mut pipeline = method_pipeline();
    pipeline.add(NestClassesPass);
    pipeline
}
