#![cfg(feature = "dev")]

use gpui::{Entity, InteractiveElement, ParentElement, Styled, div, px};
pub use yard_ui::TreeChildren;
use yard_ui::{TreeNode, TreeView};

pub type TestNode = TreeNode<usize, &'static str>;
pub type TestTree = TreeView<usize, &'static str>;
pub type TreeEntity = Entity<TestTree>;

pub fn leaf(id: usize) -> TestNode {
    TreeNode {
        id,
        label: format!("Node {id}").into(),
        data: "",
        children: TreeChildren::Leaf,
    }
}

pub fn branch(id: usize, children: Vec<TestNode>) -> TestNode {
    TestNode {
        children: TreeChildren::Loaded(children),
        ..leaf(id)
    }
}

pub fn viewport(tree: &TreeEntity, height: f32) -> impl gpui::IntoElement {
    div()
        .debug_selector(|| "TREE_VIEWPORT".into())
        .w(px(220.))
        .h(px(height))
        .flex_none()
        .child(tree.clone())
}
