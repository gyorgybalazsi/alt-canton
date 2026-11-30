# Future use cases: AI decisions and ontologies

Canton is used today mostly for financial workflows: assets, settlement and the obligations between institutions. The same ledger model fits a wider class of problems, and two directions look especially promising. Neither is built here yet.

## Choices decided by an LLM

A choice can be exercised on the strength of a language model's decision: approve this claim, pick this supplier, flag this payment. The ledger model sets one hard rule for this. Every participant that hosts an informee re-runs the choice and must reach the same result, so a choice body cannot call a model, whose answer may differ from run to run. The decision therefore happens outside the ledger, before submission, and enters the choice as an argument:

1. An agent acting for a party calls the model and gets its answer.
2. The party submits the choice with that answer as an argument, and can record evidence beside it, such as the model's name and hashes of the prompt and the output.
3. The choice body checks the answer against the rules the contract states, such as bounds, allowed values and required signatories, and every participant re-runs that check deterministically.

The ledger model then works as the guardrail an AI agent needs. An agent can exercise only the choices its party controls, every effect needs the authority of the contract's signatories, and every decision stays in the event graph, linked to the contracts it used and the ones it created.

## Ontology use cases

The second direction is the class of problems Palantir addresses with its [Ontology](https://www.palantir.com/docs/foundry/architecture-center/ontology-system): an operational model of an organization, made of objects linked to each other, with typed operations that change them. The two models line up closely:

| Palantir Ontology | Canton ledger model |
|---|---|
| Object type | Template |
| Object, with its properties | Contract, with its arguments |
| Link between objects | A contract id held in another contract's arguments, and the edges of the event graph |
| Action: a typed, parameterized edit of one or more objects, applied as one transaction | Choice: a typed, parameterized operation that archives and creates contracts in one atomic transaction |
| Submission criteria on an action | The choice's controllers, and the checks in its body |
| Function backing an action | The choice body |
| Read-only function | A non-consuming choice, or a query over the ledger |
| Action log | The ledger itself: every transaction, its actors and its effects |
| Automation | Client-side automation: an application that watches the transaction stream and exercises choices |

**Functions** compare to two things in Canton. A function that only reads objects and computes from them is like a non-consuming choice, or a query a participant runs over its store. A function that backs an action holds the logic of the edit, which is exactly what a choice body is. The difference is where the logic sits by default: an action is usually declarative rules, with code added when needed, while a choice is always code.

**Actions** are the closest match. Both are named operations with typed parameters, both are checked before they apply, and both apply as one transaction over one or more records.

**Automations** are the equivalent of client-side automation in Canton. An automation watches for a condition, such as an object entering a set or a schedule firing, and runs an action as its owner. A Canton client does the same: it reads its party's transaction stream, and when a condition holds it exercises a choice as that party. Neither lives inside the ledger, and in both the automation can do only what its owner is allowed to do. Automations already run model-backed logic in the Ontology, which is the first direction again.

### Where they differ

- **One owner, or many.** The Ontology serves one organization, on one platform, with permissions its administrators grant. Canton is built for parties that do not trust a common operator: each party's participant validates what it sees, and an edit needs the authority of every signatory.
- **Mutable or immutable.** An Ontology object is edited in place. A Canton contract never changes: a choice archives it and creates its successor, and the history is part of the ledger.
- **Freedom or determinism.** An Ontology function can call external systems and language models. A choice must give the same result wherever it runs.
- **Access control or data minimization.** The Ontology keeps all objects in one store and filters who may see them. In Canton a party's data exists only on the participants of the parties entitled to it.
- **View or record.** Ontology objects are mostly a model mapped onto datasets that other systems own. Canton contracts are the record itself.

The opportunity is the combination: ontology-style operational models shared across organizations, where no one owns the database and each organization sees only its part. alt-canton's graph store makes that combination concrete, because its ledger is already a graph of linked objects.
