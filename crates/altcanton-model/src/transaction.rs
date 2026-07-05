use crate::{CodeRef, ContractId, LocalId, PartyId};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ContractRef {
    Existing(ContractId),
    Local(LocalId),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Create {
    pub local_id: LocalId,
    pub code_ref: CodeRef,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    pub arguments: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Exercise {
    pub target: ContractRef,
    pub choice: String,
    pub actors: Vec<PartyId>,
    pub choice_observers: Vec<PartyId>,
    pub argument: serde_json::Value,
    pub consuming: bool,
    pub consequences: Vec<Action>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fetch {
    pub target: ContractRef,
    pub actors: Vec<PartyId>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Create(Create),
    Exercise(Exercise),
    Fetch(Fetch),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transaction {
    pub submitters: Vec<PartyId>,
    pub roots: Vec<Action>,
}

impl Transaction {
    /// Actions in preorder (depth-first, children in `Vec` order), each paired
    /// with its zero-based preorder index. This index is the within-transaction
    /// action order (§4) and the basis for assigned `contract_id`s.
    pub fn preorder(&self) -> Vec<(usize, &Action)> {
        let mut out = Vec::new();
        let mut counter = 0usize;
        for root in &self.roots {
            visit(root, &mut counter, &mut out);
        }
        out
    }
}

fn visit<'a>(action: &'a Action, counter: &mut usize, out: &mut Vec<(usize, &'a Action)>) {
    let idx = *counter;
    *counter += 1;
    out.push((idx, action));
    if let Action::Exercise(ex) = action {
        for child in &ex.consequences {
            visit(child, counter, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CodeRef, LocalId, PartyId};
    use serde_json::json;

    fn create(local: u32) -> Action {
        Action::Create(Create {
            local_id: LocalId(local),
            code_ref: CodeRef("mod#Iou".into()),
            signatories: vec![PartyId("alice".into())],
            observers: vec![],
            arguments: json!({"amount": 1}),
        })
    }

    #[test]
    fn preorder_visits_roots_then_consequences_depth_first() {
        // root0 = Exercise with two consequences [create(1), create(2)]; root1 = create(3)
        let tx = Transaction {
            submitters: vec![PartyId("alice".into())],
            roots: vec![
                Action::Exercise(Exercise {
                    target: ContractRef::Existing(crate::ContractId("0#0".into())),
                    choice: "Do".into(),
                    actors: vec![PartyId("alice".into())],
                    choice_observers: vec![],
                    argument: json!({}),
                    consuming: false,
                    consequences: vec![create(1), create(2)],
                }),
                create(3),
            ],
        };
        let order: Vec<usize> = tx.preorder().iter().map(|(i, _)| *i).collect();
        assert_eq!(order, vec![0, 1, 2, 3]);
    }
}
