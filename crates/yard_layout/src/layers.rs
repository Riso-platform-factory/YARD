//! The startup default and the ordered operations applied over it.

use crate::{Applied, OpError, Operation, Tree};

/// Which operation of a list was refused, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal<E> {
    pub index: usize,
    pub reason: RefusalReason<E>,
}

/// Why an operation in [`Layers::apply_all`] was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason<E> {
    Rule(E),
    Tree(OpError),
}

/// Keeps the startup tree apart from runtime layout operations.
pub struct Layers {
    default: Tree,
    user: Vec<Operation>,
    current: Tree,
    default_fixed: bool,
}

impl Layers {
    pub fn new(tree: Tree) -> Self {
        Self {
            current: tree.clone(),
            default: tree,
            user: Vec::new(),
            default_fixed: false,
        }
    }

    pub fn current(&self) -> &Tree {
        &self.current
    }

    /// Used for startup placement before fixing the default.
    pub fn current_mut(&mut self) -> Option<&mut Tree> {
        (!self.default_fixed).then_some(&mut self.current)
    }

    pub fn set_default(&mut self) {
        if self.default_fixed {
            return;
        }
        self.default_fixed = true;
        self.default = self.current.clone();
        self.user.clear();
    }

    pub fn apply(&mut self, op: Operation) -> Result<Applied, OpError> {
        let (applied, index) = Self::apply_step(&mut self.current, &op)?;
        self.user.push(op);
        self.log_applied(self.user.len() - 1, &applied, index);
        Ok(applied)
    }

    /// Applies the operations in order, or none of them. Each result includes
    /// the slot index resolved at that step for an add or move.
    pub fn apply_all<E>(
        &mut self,
        operations: Vec<Operation>,
        mut check: impl FnMut(&Tree, &Operation) -> Result<(), E>,
    ) -> Result<Vec<(Applied, Option<usize>)>, Refusal<E>> {
        if operations.is_empty() {
            return Ok(Vec::new());
        }
        let mut candidate = self.current.clone();
        let mut applied = Vec::with_capacity(operations.len());
        for (index, operation) in operations.iter().enumerate() {
            check(&candidate, operation).map_err(|reason| Refusal {
                index,
                reason: RefusalReason::Rule(reason),
            })?;
            let outcome = Self::apply_step(&mut candidate, operation).map_err(|error| Refusal {
                index,
                reason: RefusalReason::Tree(error),
            })?;
            applied.push(outcome);
        }
        self.current = candidate;
        self.user.extend(operations);
        Ok(applied)
    }

    fn apply_step(tree: &mut Tree, op: &Operation) -> Result<(Applied, Option<usize>), OpError> {
        tree.apply_quiet(op)
            .inspect_err(|error| op.log_outcome(Err(error)))
    }

    /// Logs a committed operation in its caller's span. `step` is its zero-based
    /// position in the user layer and `index` its slot position at that step.
    pub fn log_applied(&self, step: usize, applied: &Applied, index: Option<usize>) {
        self.user[step].log_outcome(Ok((applied, index)));
        tracing::debug!(user_layer = step + 1, "recorded");
    }

    pub fn reset(&mut self) -> usize {
        let dropped = self.user.len();
        if dropped == 0 {
            tracing::debug!("nothing to reset");
            return 0;
        }
        self.current = self.default.clone();
        self.user.clear();
        tracing::debug!(dropped, "user layer dropped");
        dropped
    }

    pub fn user_layer(&self) -> &[Operation] {
        &self.user
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ComponentId, Node, NodeId, Position, SlotName};

    fn id(value: &str) -> NodeId {
        NodeId::parse(value).unwrap()
    }

    fn node(value: &str) -> Node {
        Node {
            id: id(value),
            component: ComponentId::parse("tour.card").unwrap(),
            extension: "tour".into(),
            props: crate::Props::new(),
        }
    }

    fn tree() -> Tree {
        let mut tree = Tree::default();
        tree.place_root(node("root")).unwrap();
        for (child, parent, slot) in [
            ("left", "root", "body"),
            ("right", "root", "body"),
            ("aside", "root", "side"),
            ("inner", "left", "body"),
        ] {
            tree.place(node(child), &id(parent), SlotName::parse(slot).unwrap())
                .unwrap();
        }
        tree.set_hidden(&id("inner"), true).unwrap();
        tree
    }

    type Walk = Vec<(Node, bool, Vec<(SlotName, Vec<Node>)>)>;

    fn walk(tree: &Tree) -> Walk {
        fn visit(tree: &Tree, node: &Node, out: &mut Walk) {
            out.push((
                node.clone(),
                tree.is_hidden(&node.id),
                tree.slots(&node.id)
                    .map(|(slot, children)| (slot.clone(), children.to_vec()))
                    .collect(),
            ));
            for (_, children) in tree.slots(&node.id) {
                for child in children {
                    visit(tree, child, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(root) = tree.root() {
            visit(tree, root, &mut out);
        }
        out
    }

    #[test]
    fn records_only_accepted_operations_in_order() {
        let mut layers = Layers::new(tree());
        let operations = [
            Operation::SetHidden {
                node: id("left"),
                hidden: true,
            },
            Operation::Move {
                node: id("right"),
                parent: id("left"),
                slot: SlotName::parse("body").unwrap(),
                at: Position::Index(0),
            },
            Operation::SetHidden {
                node: id("left"),
                hidden: false,
            },
            // An accepted no-op is still a successful operation.
            Operation::SetHidden {
                node: id("left"),
                hidden: false,
            },
        ];
        for operation in &operations {
            layers.apply(operation.clone()).unwrap();
            let before = walk(layers.current());
            assert_eq!(
                layers.apply(Operation::Remove { node: id("root") }),
                Err(OpError::Root)
            );
            assert_eq!(walk(layers.current()), before);
        }
        assert_eq!(layers.user_layer(), operations);
    }

    #[test]
    fn reset_restores_the_exact_default_walk() {
        let tree = tree();
        let expected = walk(&tree);
        let mut layers = Layers::new(tree);
        for operation in [
            Operation::SetHidden {
                node: id("inner"),
                hidden: false,
            },
            Operation::Move {
                node: id("aside"),
                parent: id("right"),
                slot: SlotName::parse("body").unwrap(),
                at: Position::Index(0),
            },
            Operation::Remove { node: id("left") },
            Operation::Add {
                node: node("added"),
                parent: id("root"),
                slot: SlotName::parse("other").unwrap(),
                at: Position::Last,
            },
        ] {
            layers.apply(operation).unwrap();
        }
        assert_ne!(walk(layers.current()), expected);
        assert_eq!(layers.reset(), 4);
        assert_eq!(walk(layers.current()), expected);
        assert!(layers.user_layer().is_empty());
    }

    #[test]
    fn empty_reset_changes_nothing() {
        let mut layers = Layers::new(tree());
        let expected = walk(layers.current());
        assert_eq!(layers.reset(), 0);
        assert_eq!(walk(layers.current()), expected);
        assert!(layers.user_layer().is_empty());
        let mut empty = Layers::new(Tree::default());
        assert_eq!(empty.reset(), 0);
        assert!(empty.current().root().is_none());
    }

    #[test]
    fn startup_mutation_closes_when_the_default_is_fixed() {
        let mut layers = Layers::new(Tree::default());
        *layers.current_mut().unwrap() = tree();
        layers.set_default();
        assert!(layers.current_mut().is_none());
        layers
            .apply(Operation::Remove { node: id("left") })
            .unwrap();
        layers.reset();
        assert!(layers.current_mut().is_none());
    }

    #[test]
    fn fixing_default_again_preserves_the_first_default_and_user_layer() {
        let mut layers = Layers::new(tree());
        let expected = walk(layers.current());
        layers.set_default();
        layers
            .apply(Operation::Remove { node: id("left") })
            .unwrap();
        layers.set_default();
        assert_eq!(layers.user_layer().len(), 1);
        assert_eq!(layers.reset(), 1);
        assert_eq!(walk(layers.current()), expected);
    }

    #[test]
    fn set_default_clears_the_layer_and_fixes_startup_placements() {
        let mut layers = Layers::new(Tree::default());
        *layers.current_mut().unwrap() = tree();
        layers
            .apply(Operation::Remove { node: id("right") })
            .unwrap();
        let expected = walk(layers.current());
        layers.set_default();
        assert!(layers.user_layer().is_empty());
        layers
            .apply(Operation::Remove { node: id("left") })
            .unwrap();
        assert_eq!(layers.reset(), 1);
        assert_eq!(walk(layers.current()), expected);
    }

    #[test]
    fn apply_all_applies_operations_in_order_and_records_each() {
        let mut layers = Layers::new(tree());
        layers.set_default();
        let operations = vec![
            Operation::Add {
                node: node("fresh"),
                parent: id("root"),
                slot: SlotName::parse("body").unwrap(),
                at: Position::Last,
            },
            Operation::SetHidden {
                node: id("left"),
                hidden: true,
            },
            Operation::Move {
                node: id("right"),
                parent: id("fresh"),
                slot: SlotName::parse("body").unwrap(),
                at: Position::First,
            },
            Operation::SetHidden {
                node: id("left"),
                hidden: false,
            },
        ];
        let applied = layers
            .apply_all::<()>(operations.clone(), |_, _| Ok(()))
            .unwrap();
        assert_eq!(
            applied,
            vec![
                (Applied::Added, Some(2)),
                (Applied::SetHidden(true), None),
                (Applied::Moved, Some(0)),
                (Applied::SetHidden(true), None),
            ]
        );
        assert_eq!(layers.user_layer(), operations.as_slice());
        assert!(!layers.current().is_hidden(&id("left")));
        let mut expected = tree();
        for op in operations {
            expected.apply(op).unwrap();
        }
        assert_eq!(walk(layers.current()), walk(&expected));
    }

    #[test]
    fn apply_all_check_sees_evolving_candidate_tree() {
        let mut layers = Layers::new(tree());
        layers.set_default();
        let mut seen = Vec::new();
        let operations = vec![
            Operation::SetHidden {
                node: id("left"),
                hidden: true,
            },
            Operation::Move {
                node: id("right"),
                parent: id("left"),
                slot: SlotName::parse("body").unwrap(),
                at: Position::Index(0),
            },
            Operation::SetHidden {
                node: id("left"),
                hidden: false,
            },
        ];
        layers
            .apply_all::<()>(operations, |candidate, op| {
                let left_hidden = candidate.is_hidden(&id("left"));
                let right_in_left = candidate
                    .slots(&id("left"))
                    .find(|(slot, _)| slot.as_str() == "body")
                    .is_some_and(|(_, children)| children.iter().any(|c| c.id == id("right")));
                seen.push((op.clone(), left_hidden, right_in_left));
                Ok(())
            })
            .unwrap();
        assert_eq!(seen.len(), 3);
        assert!(!seen[0].1 && !seen[0].2);
        assert!(seen[1].1 && !seen[1].2);
        assert!(seen[2].1 && seen[2].2);
    }

    #[test]
    fn apply_all_refused_by_check_at_first_middle_and_last_changes_nothing() {
        for fail_at in [0, 1, 2] {
            let mut layers = Layers::new(tree());
            layers.set_default();
            let before = walk(layers.current());
            let operations = vec![
                Operation::SetHidden {
                    node: id("left"),
                    hidden: true,
                },
                Operation::SetHidden {
                    node: id("right"),
                    hidden: true,
                },
                Operation::SetHidden {
                    node: id("aside"),
                    hidden: true,
                },
            ];
            let mut step = 0;
            let result = layers.apply_all(operations, |_, _| {
                let current = step;
                step += 1;
                if current == fail_at {
                    Err("rule denied")
                } else {
                    Ok(())
                }
            });
            assert_eq!(
                result,
                Err(Refusal {
                    index: fail_at,
                    reason: RefusalReason::Rule("rule denied"),
                })
            );
            assert_eq!(walk(layers.current()), before);
            assert!(layers.user_layer().is_empty());
        }
    }

    #[test]
    fn apply_all_refused_by_tree_at_first_middle_and_last_changes_nothing() {
        let cases = [
            (
                0,
                vec![
                    Operation::Remove { node: id("root") },
                    Operation::SetHidden {
                        node: id("left"),
                        hidden: true,
                    },
                    Operation::SetHidden {
                        node: id("right"),
                        hidden: true,
                    },
                ],
            ),
            (
                1,
                vec![
                    Operation::SetHidden {
                        node: id("left"),
                        hidden: true,
                    },
                    Operation::Remove { node: id("root") },
                    Operation::SetHidden {
                        node: id("right"),
                        hidden: true,
                    },
                ],
            ),
            (
                2,
                vec![
                    Operation::SetHidden {
                        node: id("left"),
                        hidden: true,
                    },
                    Operation::SetHidden {
                        node: id("right"),
                        hidden: true,
                    },
                    Operation::Remove { node: id("root") },
                ],
            ),
        ];
        for (fail_at, operations) in cases {
            let mut layers = Layers::new(tree());
            layers.set_default();
            let before = walk(layers.current());
            let result = layers.apply_all::<()>(operations, |_, _| Ok(()));
            assert_eq!(
                result,
                Err(Refusal {
                    index: fail_at,
                    reason: RefusalReason::Tree(OpError::Root),
                })
            );
            assert_eq!(walk(layers.current()), before);
            assert!(layers.user_layer().is_empty());
        }
    }

    #[test]
    fn apply_all_empty_list_is_a_noop() {
        let mut layers = Layers::new(tree());
        layers.set_default();
        let before = walk(layers.current());
        let mut checked = false;
        let result = layers.apply_all::<()>(Vec::new(), |_, _| {
            checked = true;
            Ok(())
        });
        assert_eq!(result, Ok(Vec::new()));
        assert!(!checked);
        assert_eq!(walk(layers.current()), before);
        assert!(layers.user_layer().is_empty());
    }

    #[test]
    fn apply_all_after_earlier_operations_and_reset() {
        let mut layers = Layers::new(tree());
        let default = walk(layers.current());
        layers.set_default();
        let first = Operation::SetHidden {
            node: id("aside"),
            hidden: true,
        };
        layers.apply(first.clone()).unwrap();
        let after_first = walk(layers.current());

        let refused = layers.apply_all(
            vec![
                Operation::SetHidden {
                    node: id("left"),
                    hidden: true,
                },
                Operation::Remove { node: id("root") },
            ],
            |_, _| Ok::<_, ()>(()),
        );
        assert_eq!(
            refused,
            Err(Refusal {
                index: 1,
                reason: RefusalReason::Tree(OpError::Root),
            })
        );
        assert_eq!(walk(layers.current()), after_first);
        assert_eq!(layers.user_layer(), std::slice::from_ref(&first));

        let batch = vec![
            Operation::SetHidden {
                node: id("left"),
                hidden: true,
            },
            Operation::SetHidden {
                node: id("right"),
                hidden: true,
            },
        ];
        layers
            .apply_all::<()>(batch.clone(), |_, _| Ok(()))
            .unwrap();
        let mut expected_layer = vec![first];
        expected_layer.extend(batch);
        assert_eq!(layers.user_layer(), expected_layer.as_slice());

        assert_eq!(layers.reset(), 3);
        assert_eq!(walk(layers.current()), default);
        assert!(layers.user_layer().is_empty());
    }
}
