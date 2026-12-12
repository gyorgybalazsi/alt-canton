# ACS commitments

No participant holds the whole ledger, so no participant can tell by itself that its part of the
ledger agrees with everyone else's. A missed message, a bug in the apply path, a view one host
discarded, or a dishonest host would each leave two participants that share contracts with
different stores, and nothing would say so. ACS commitments are Canton's answer: two participants
that share active contracts periodically exchange a signed digest of exactly those contracts, and
each reports a mismatch. Matching commitments also tell a participant when it may
[prune](pruning.md) its history.

## How it works

**Periods follow record time.** Every message a synchronizer orders carries a record time. Each
domain divides record time into periods of its *reconciliation interval*, a parameter on its
[topology ledger](topology.md), 60 seconds by default as in Canton. Every participant on a domain
receives every sequence, with the same record times, so all of them close their periods at the
same points.

**A digest per counter-participant.** For every contract a participant's parties are stakeholders
of, the participant adds an element for each pair of a local stakeholder and a stakeholder of the
contract to that stakeholder's party digest. A participant digest is the sum of the party digests
of the parties another participant hosts. The hash is a reimplementation of Canton's
`LtHash16Blake3`, which is homomorphic (an archive subtracts exactly what the create added), so a
digest changes in constant time per contract change and never needs a scan. A reassignment counts
as Canton counts it: an unassignment cancels the activation before it.

**An exchange per period.** When a participant applies the first message stamped past a period's
end, it closes the period and sends each counter-participant it shares contracts with a commitment:
the period, the digest, and its signature, made with its member key. The commitments of one round
are one ordered message, addressed one envelope per recipient. Each participant sends after a
random delay of up to 0.9 of the interval, Canton's default, so the rounds of a large network do not
arrive at once.

**Matching.** A receiving participant checks that the commitment names it, that its period has
ended, and the signature against the sender's key as of the period's end. Then it compares the
digest with its own for that peer and period:

| Log event | Level | Meaning |
|---|---|---|
| `commitment matched` | INFO | The two stores agree on what they share |
| `ACS commitment mismatch` | WARN | They differ; the event carries both digests, the periods and the peer |
| `commitment refused` | WARN | The commitment failed a check: wrong recipient, period not over, or a bad signature |
| `unexpected commitment` | INFO | The commitment overlaps no period this participant has open |

**A mismatch is an alarm, not a stop.** Nothing is rejected or halted, as in Canton: if a mismatch
stopped a participant, any counter-participant could halt it by sending a wrong digest. Every
received commitment is stored as signed evidence.

**A consistency check at start.** At every start, a participant rebuilds its digests from its
active contracts and compares them with the stored ones, as Canton's digest consistency check
does. A difference is reported, which catches a store changed by hand rather than by processing.

## Seeing it

The [network demo](../guide/demos.md) ends with the check. It sets the interval to 5 s, has alice
create a contract she shares with bob, and waits until each side has matched the other's
commitment, then prints the period that matched. A mismatch is just as real elsewhere: in the
multi-host demo `p3` discards a view its co-hosts commit, so `p3` lacks a contract `p1` and `p2`
hold, and their commitments with `p3` would mismatch for as long as that contract lives.

## Compared with Canton

Read against Canton's redesigned commitment pipeline. **Adopted:** the record-time grid and the
reconciliation interval as a synchronizer parameter, the per-party and per-participant digests,
`LtHash16Blake3`, the reassignment counting, the random send delay, signed commitments kept as
evidence, matching by period, alarm only, and the consistency check. **Left out:** the
self-addressed summary and catch-up mode, which serve load and batching this project does not
carry.

## Limits

- No tool opens a mismatched commitment to find the contract that differs, as Canton's
  `OpenCommitment` and `InspectCommitmentContracts` admin calls do.
- A participant that hosts a party only from a later hosting never received the party's earlier
  contracts; Canton closes that gap with party replication, which alt-canton does not have, and
  the topology refuses to add a host to an existing party.

## Further reading

- [ACS commitments design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-11-14-altcanton-acs-commitments-design.md),
  with the Canton sources each rule was read from
- [Pruning a participant's history](pruning.md), which waits for matching commitments
- Canton's participant inspection service, which reads and opens commitments:
  [`LookupReceivedAcsCommitments`](https://docs.canton.network/reference/admin-api/protobuf/operations/com-digitalasset-canton-admin-participant-v30/participantinspectionservice/lookupreceivedacscommitments)
