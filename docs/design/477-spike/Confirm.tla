---- MODULE Confirm ----
\* Throwaway sizing spike for #477. Not the design's model.
EXTENDS Naturals, Sequences, FiniteSets, TLC

CONSTANTS Parts,      \* participants hosting the one signatory of every contract
          Byz,        \* subset of Parts that may answer anything
          Reqs,       \* requests; each consumes Contract
          Timeout,    \* confirmation timeout in record-time ticks
          MaxTime,
          OrderLocks  \* TRUE: the ordering layer refuses a second nullifier holder

Honest == Parts \ Byz

VARIABLES log, now, pos, mpos, active, locked, pending, agg, verdict, held, applied

vars == <<log, now, pos, mpos, active, locked, pending, agg, verdict, held, applied>>

Init ==
  /\ log = << >>  /\ now = 0
  /\ pos = [p \in Parts |-> 0] /\ mpos = 0
  /\ active = [p \in Parts |-> TRUE]          \* the one contract, per participant store
  /\ locked = [p \in Parts |-> {}]            \* requests holding the participant lock
  /\ pending = [p \in Parts |-> {}]
  /\ agg = [r \in Reqs |-> "none"]            \* none | open | done
  /\ verdict = [r \in Reqs |-> "none"]        \* mediator's verdict
  /\ held = {}                                \* order-time nullifier holders
  /\ applied = [p \in Parts |-> {}]           \* requests p committed

Emit(m) == log' = Append(log, [m EXCEPT !.t = now])

Submit(r) ==
  /\ \A i \in 1..Len(log) : ~(log[i].k = "req" /\ log[i].r = r)
  /\ IF OrderLocks THEN held = {} ELSE TRUE
  /\ Emit([k |-> "req", r |-> r, t |-> 0])
  /\ held' = IF OrderLocks THEN held \cup {r} ELSE held
  /\ UNCHANGED <<now, pos, mpos, active, locked, pending, agg, verdict, applied>>

Tick == now < MaxTime /\ now' = now + 1 /\ UNCHANGED <<log, pos, mpos, active, locked, pending, agg, verdict, held, applied>>

\* An honest participant reads its next delivery.
Read(p) ==
  /\ p \in Honest /\ pos[p] < Len(log)
  /\ LET m == log[pos[p] + 1] IN
     /\ pos' = [pos EXCEPT ![p] = @ + 1]
     /\ CASE m.k = "req" ->
             LET ok == active[p] /\ locked[p] = {} IN
             /\ locked' = IF ok THEN [locked EXCEPT ![p] = {m.r}] ELSE locked
             /\ pending' = [pending EXCEPT ![p] = @ \cup {m.r}]
             /\ Emit([k |-> "resp", r |-> m.r, p |-> p, ok |-> ok, t |-> 0])
             /\ UNCHANGED <<active, applied>>
          [] m.k = "verdict" ->
             /\ IF m.r \in pending[p] /\ m.ok
                  THEN /\ active' = [active EXCEPT ![p] = FALSE]
                       /\ applied' = [applied EXCEPT ![p] = @ \cup {m.r}]
                  ELSE UNCHANGED <<active, applied>>
             /\ locked' = [locked EXCEPT ![p] = @ \ {m.r}]
             /\ pending' = [pending EXCEPT ![p] = @ \ {m.r}]
             /\ UNCHANGED log
          [] OTHER -> UNCHANGED <<log, active, locked, pending, applied>>
  /\ UNCHANGED <<now, mpos, agg, verdict, held>>

\* A Byzantine participant answers anything for any request it has seen ordered.
ByzAnswer(p, r, ok) ==
  /\ p \in Byz
  /\ \E i \in 1..Len(log) : log[i].k = "req" /\ log[i].r = r
  /\ Emit([k |-> "resp", r |-> r, p |-> p, ok |-> ok, t |-> 0])
  /\ UNCHANGED <<now, pos, mpos, active, locked, pending, agg, verdict, held, applied>>

Votes(r) == {i \in 1..mpos : log[i].k = "resp" /\ log[i].r = r}
ReqTime(r) == CHOOSE i \in 1..Len(log) : log[i].k = "req" /\ log[i].r = r

Decide(r, ok) ==
  /\ verdict' = [verdict EXCEPT ![r] = IF ok THEN "approve" ELSE "reject"]
  /\ agg' = [agg EXCEPT ![r] = "done"]
  /\ Emit([k |-> "verdict", r |-> r, ok |-> ok, t |-> 0])
  /\ held' = held \ {r}

\* The mediator reads its next delivery and may decide.
MRead ==
  /\ mpos < Len(log)
  /\ LET m == log[mpos + 1] IN
     /\ mpos' = mpos + 1
     /\ IF m.k = "req" /\ agg[m.r] = "none"
          THEN agg' = [agg EXCEPT ![m.r] = "open"] /\ UNCHANGED <<log, verdict, held>>
        ELSE IF m.k = "resp" /\ agg[m.r] = "open" /\ m.t <= log[ReqTime(m.r)].t + Timeout
          THEN IF ~m.ok THEN Decide(m.r, FALSE)
               ELSE IF \A p \in Parts : \E i \in Votes(m.r) \cup {mpos + 1} :
                         log[i].k = "resp" /\ log[i].r = m.r /\ log[i].p = p /\ log[i].ok
                    THEN Decide(m.r, TRUE)
                    ELSE UNCHANGED <<log, verdict, held, agg>>
        ELSE UNCHANGED <<log, verdict, held, agg>>
  /\ UNCHANGED <<now, pos, active, locked, pending, applied>>

MTimeout(r) ==
  /\ agg[r] = "open" /\ now > log[ReqTime(r)].t + Timeout
  /\ Decide(r, FALSE)
  /\ UNCHANGED <<now, pos, mpos, active, locked, pending, applied>>

Next ==
  \/ \E r \in Reqs : Submit(r) \/ MTimeout(r)
  \/ Tick \/ MRead
  \/ \E p \in Parts : Read(p)
  \/ \E p \in Byz, r \in Reqs, ok \in BOOLEAN : ByzAnswer(p, r, ok)

\* Properties
NoDoubleSpend == \A p \in Honest : Cardinality(applied[p]) <= 1
Finality == \A r \in Reqs : verdict[r] # "none" => agg[r] = "done"
Agreement == \A p, q \in Honest : \A r \in Reqs :
   (r \in applied[p] /\ pos[q] = Len(log) /\ pending[q] = {}) => r \in applied[q] \/ ~(\E i \in 1..pos[q] : log[i].k = "req" /\ log[i].r = r)
MaxLog == Len(log) <= 10
====
