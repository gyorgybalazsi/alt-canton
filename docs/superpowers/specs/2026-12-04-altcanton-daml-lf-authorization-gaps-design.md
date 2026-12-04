# Closing three Daml-LF gaps in the contract language

**Status:** approved 2026-12-04. György chose "Fix all three, Canton's way" after the comparison of
the contract language with the Daml-LF paper (Bernauer et al., *Daml: A Smart Contract Language for
Securely Automating Real-World Multi-Party Business Workflows*, arXiv 2303.03749, §2.3, §3.6, §4.2).

**Sources**, read 2026-12-04:

- digital-asset/canton at `3694e3f`:
  `community/daml-lf/interpreter/src/main/scala/com/digitalasset/daml/lf/speedy/AuthorizationChecker.scala`
  (`DefaultAuthorizationChecker.authorizeCreate`, `authorizeFetch`, `authorizeExercise`),
  `.../speedy/PartialTransaction.scala` (`insertCreate`, `insertFetch`, `beginExercises`,
  `RootContextInfo.authorizers`),
  `community/base/src/main/scala/com/digitalasset/canton/data/ViewParticipantData.scala`
  (`rootActionE`, `RootAction.authorizers`), and
  `community/participant/.../validation/ModelConformanceChecker.scala` (`reInterpret`).
- digital-asset/daml at `9d1d92a`: `sdk/compiler/damlc/daml-stdlib-src/DA/Internal/Template.daml`,
  "The data type corresponding to the implicit `Archive` choice in every template."

This document reimplements, and ports nothing.

## A1. The interpreter checks authorization as it goes

**Gap.** The interpreter ran every choice body before anything judged authorization. Layer 1 and
check 6 judged the finished tree. A body's rejection text reaches the client verbatim
(`submission.rs` maps `ExErr::Reject` to `invalid_argument`), so a submitter without authority
could run a body and read what its asserts say about contracts it may not see.

**Canton.** Speedy keeps an authorization context per frame. The root's is the committers
(`RootContextInfo.authorizers`). An exercise's body gets the target's signatories and the acting
parties. `insertCreate` checks the signatories, `beginExercises` checks the actors before the body
runs, and `insertFetch` checks the fetch, each failing at once with `FailedAuthorization`.

**Here.** `run_one` takes the root context as a parameter, the submitters for a command, and each body's `HostState` carries its own:
the target's signatories and the exercise's actors. `do_create` checks after the precondition and
the party exports, as `insertCreate` runs after Speedy evaluated them. `run_exercise` checks after
the controller and choice-observer exports and before the body. Layer 1 and check 6 stay as the
validators: this check stops early, it does not replace them. (Amended below: check 6's internal
half went, because conformance now does its work.)

**A view core's root context** is the top action's recorded required authorizers, as Canton's
`RootAction.authorizers` is: a create's signatories, an exercise's actors, a fetch's actors. A
recipient does not hold the parent's context, and §9's check 6 and gap rule judge the top itself.

## A2. A fetch needs a stakeholder's authority

**Gap.** A fetch's actors were the calling choice's controllers, or whatever a client's
`FetchCommand` named, and nothing compared them with the fetched contract's stakeholders. A body
could read a contract none of whose stakeholders authorized anything in the transaction.

**Canton.** `insertFetch` sets the acting parties to the context's authorizers intersected with the
contract's stakeholders, and `authorizeFetch` passes only when that intersection is non-empty. The
paper states the same rule: `A ∩ (S ∪ O) ≠ {}`.

**Here.** `do_fetch` sets the actors to the context's authorizers that are stakeholders of the
target, sorted, and rejects an empty set. Layer 1's authorization check also requires every
recorded actor to be a stakeholder of the target, which Speedy guarantees by construction and
conformance enforces for a view. A `FetchCommand` names no actors any more: the submitters are the
root context, as for every other command, and its field 2 is reserved.

**What a ledger now records differently.** A fetch inside a choice body records the stakeholders
among the body's authorizers, not the choice's controllers. A fetch's informees are its target's
signatories and its actors, so a controller who is not a stakeholder of the fetched contract no
longer counts as an informee of the fetch through it. A controller is still an informee of the
exercise that contains it.

## A3. Every template has an Archive choice

Built separately, after A1 and A2. `guest!` generates, for every listed template, a consuming
choice named `Archive` with no argument, controlled by the template's signatories, whose body does
nothing, as Daml's compiler does. An author's own choice named `Archive` on a listed template is
then a duplicate, which `guest!` already rejects. The host does not demand the choice: like Daml,
which puts it in the compiler rather than in Daml-LF, the guarantee belongs to the language, and a
hand-written dispatch table can omit it.

## Amendment, 2026-12-04: check 6 keeps only the gap rule

A1 left check 6's internal half in place, and it then judged exactly what conformance judges:
conformance re-runs a top's whole subtree with the interpreter's checks, so it rejects every
internally unauthorized edge first. Replacing the internal half with a pass left every
participant test green. Canton's `AuthorizationValidator` holds only
`checkAuthorizersAreNotHosted`, and the engine checks the rest during model conformance, so the
internal half is removed and check 6 holds the gap rule alone. Its cases move to
`authorization_as_it_goes.rs` and `confirm.rs`. György accepted this on 2026-12-04.

