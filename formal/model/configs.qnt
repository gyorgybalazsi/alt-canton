// The configurations the checker runs, one module each. README.md says which
// property each checks and how big it is. A `_sab...` module repeats a configuration
// with one sabotage switch on, which must make a property fail.

// Two requests spend contract c, whose signatory p1 hosts and an observer p2.
module spend {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c"),
    Holders = Map("c" -> Set("p1", "p2")),
    Reqs = Set("r1", "r2"),
    ViewsOf = Map("r1" -> Set("v1"), "r2" -> Set("v2")),
    Consumes = Map("v1" -> Set("c"), "v2" -> Set("c")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p1")),
    MaxSubmits = 1,
    Timeout = 0,
    MaxTime = 1,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

// spend with a third request, whose verdict can arrive while the first holds its lock. Two requests spend contract c, whose signatory p1 hosts and an observer p2; a third spends d, whose signatory p2 hosts.
module spend3 {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c", "d"),
    Holders = Map("c" -> Set("p1", "p2"), "d" -> Set("p1", "p2")),
    Reqs = Set("r1", "r2", "r3"),
    ViewsOf = Map("r1" -> Set("v1"), "r2" -> Set("v2"), "r3" -> Set("v3")),
    Consumes = Map("v1" -> Set("c"), "v2" -> Set("c"), "v3" -> Set("d")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2"), "v3" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p1"), "v3" -> Set("p2")),
    MaxSubmits = 1,
    Timeout = 0,
    MaxTime = 0,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

// One request, spending contract c, whose signatory p1 hosts and an observer p2, ordered at most twice.
module replay {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c"),
    Holders = Map("c" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1")),
    Consumes = Map("v1" -> Set("c")),
    Recipients = Map("v1" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1")),
    MaxSubmits = 2,
    Timeout = 0,
    MaxTime = 0,
    LocalFail = false,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

// One request with two views, each confirmed by the other participant's party, ordered at most twice.
module agree {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

// agree, with the mediator's ordering tasks finishing in any order, as the code's do: expected failure E5 breaks Agreement.
module agree_e5 {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module spend_sabLateCount {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c"),
    Holders = Map("c" -> Set("p1", "p2")),
    Reqs = Set("r1", "r2"),
    ViewsOf = Map("r1" -> Set("v1"), "r2" -> Set("v2")),
    Consumes = Map("v1" -> Set("c"), "v2" -> Set("c")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p1")),
    MaxSubmits = 1,
    Timeout = 0,
    MaxTime = 1,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = true,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module spend_sabNoCheck8 {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c"),
    Holders = Map("c" -> Set("p1", "p2")),
    Reqs = Set("r1", "r2"),
    ViewsOf = Map("r1" -> Set("v1"), "r2" -> Set("v2")),
    Consumes = Map("v1" -> Set("c"), "v2" -> Set("c")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p1")),
    MaxSubmits = 1,
    Timeout = 0,
    MaxTime = 1,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = true,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module spend_sabWriteFailed {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c"),
    Holders = Map("c" -> Set("p1", "p2")),
    Reqs = Set("r1", "r2"),
    ViewsOf = Map("r1" -> Set("v1"), "r2" -> Set("v2")),
    Consumes = Map("v1" -> Set("c"), "v2" -> Set("c")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p1")),
    MaxSubmits = 1,
    Timeout = 0,
    MaxTime = 1,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = true,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module spend_sabDeadlineEq {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c"),
    Holders = Map("c" -> Set("p1", "p2")),
    Reqs = Set("r1", "r2"),
    ViewsOf = Map("r1" -> Set("v1"), "r2" -> Set("v2")),
    Consumes = Map("v1" -> Set("c"), "v2" -> Set("c")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p1")),
    MaxSubmits = 1,
    Timeout = 0,
    MaxTime = 1,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = true,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module spend3_sabReleaseAny {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c", "d"),
    Holders = Map("c" -> Set("p1", "p2"), "d" -> Set("p1", "p2")),
    Reqs = Set("r1", "r2", "r3"),
    ViewsOf = Map("r1" -> Set("v1"), "r2" -> Set("v2"), "r3" -> Set("v3")),
    Consumes = Map("v1" -> Set("c"), "v2" -> Set("c"), "v3" -> Set("d")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2"), "v3" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p1"), "v3" -> Set("p2")),
    MaxSubmits = 1,
    Timeout = 0,
    MaxTime = 0,
    LocalFail = true,
    OrderInSequence = false,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = true,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module agree_sabAnyApprove {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = true,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module agree_sabLateCount {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = true,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module agree_sabWriteFailed {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = true,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module agree_sabReplayFlip {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = true,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module replay_sabIgnoreNotice {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c"),
    Holders = Map("c" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1")),
    Consumes = Map("v1" -> Set("c")),
    Recipients = Map("v1" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1")),
    MaxSubmits = 2,
    Timeout = 0,
    MaxTime = 0,
    LocalFail = false,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = true,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module agree_sabNoticeFirst {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = false,
    SabNoticeFirst = true,
  ).* from "./confirm"
}

module agree_sabIgnoreNotice {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = false,
    SabIgnoreNotice = true,
    SabNoticeFirst = false,
  ).* from "./confirm"
}

module agree_sabDeadlineEq {
  import confirm(
    Parts = Set("p1", "p2"),
    Contracts = Set("c1", "c2"),
    Holders = Map("c1" -> Set("p1", "p2"), "c2" -> Set("p1", "p2")),
    Reqs = Set("r1"),
    ViewsOf = Map("r1" -> Set("v1", "v2")),
    Consumes = Map("v1" -> Set("c1"), "v2" -> Set("c2")),
    Recipients = Map("v1" -> Set("p1", "p2"), "v2" -> Set("p1", "p2")),
    Confirmers = Map("v1" -> Set("p1"), "v2" -> Set("p2")),
    MaxSubmits = 2,
    Timeout = 1,
    MaxTime = 2,
    LocalFail = true,
    OrderInSequence = true,
    SabAnyApprove = false,
    SabLateCount = false,
    SabNoCheck8 = false,
    SabWriteFailed = false,
    SabReleaseAny = false,
    SabReplayFlip = false,
    SabDeadlineEq = true,
    SabIgnoreNotice = false,
    SabNoticeFirst = false,
  ).* from "./confirm"
}
