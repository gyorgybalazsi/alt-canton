// A Go port of example-contracts/counter, for issue #427. Hand-written against the
// wit-bindgen-go bindings, with no SDK: everything guest! and #[derive(Payload)] generate
// for the Rust counter is written out here by hand.
package main

import (
	"encoding/hex"

	"example.com/counter/gen/alt/contract/contract"
	"example.com/counter/gen/alt/contract/ledger"
	"go.bytecodealliance.org/cm"
)

const module = "counter"

// The Rust counter's schema() bytes, copied: a Go SDK would have to generate these.
var schemaHex = "00000013616c7463616e746f6e2d736368656d612d763200000007636f756e74657200000005312e302e30000000040000000f636f756e7465723a436f756e74657200000007636f756e74657200000005312e302e300000000002000000056f776e65720700000005636f756e740200000011636f756e7465723a496e6372656d656e7400000007636f756e74657200000005312e302e30000000000000000016636f756e7465723a496e6372656d656e744f7468657200000007636f756e74657200000005312e302e300000000001000000056f74686572080d0000000f636f756e7465723a436f756e7465720000000d636f756e7465723a526563757200000007636f756e74657200000005312e302e3000000000000000000100000007436f756e7465720d0000000f636f756e7465723a436f756e7465720000000300000007436f756e74657200000009496e6372656d656e740d00000011636f756e7465723a496e6372656d656e74080d0000000f636f756e7465723a436f756e7465720100000007436f756e7465720000000e496e6372656d656e744f746865720d00000016636f756e7465723a496e6372656d656e744f74686572080d0000000f636f756e7465723a436f756e7465720000000007436f756e7465720000000552656375720d0000000d636f756e7465723a5265637572080d0000000f636f756e7465723a436f756e74657200000000000000000000000000"

type counter struct {
	owner string
	count int64
}

func field(v ledger.Value, name string) (ledger.Node, bool) {
	nodes := v.Nodes.Slice()
	if len(nodes) == 0 {
		return ledger.Node{}, false
	}
	rec := nodes[0].Record()
	if rec == nil {
		return ledger.Node{}, false
	}
	for _, f := range rec.Slice() {
		if f.F0 == name {
			return nodes[f.F1], true
		}
	}
	return ledger.Node{}, false
}

func decodeCounter(p ledger.Payload) (counter, string) {
	if p.Code.Module != module || p.Code.Name != "Counter" {
		return counter{}, "not a counter:Counter payload"
	}
	o, ok := field(p.Args, "owner")
	if !ok || o.Party() == nil {
		return counter{}, "owner: expected a party"
	}
	c, ok := field(p.Args, "count")
	if !ok || c.Int64() == nil {
		return counter{}, "count: expected an int"
	}
	return counter{owner: *o.Party(), count: *c.Int64()}, ""
}

func encodeCounter(c counter) ledger.Payload {
	nodes := []ledger.Node{
		ledger.NodeRecord(cm.ToList([]cm.Tuple[string, uint32]{{F0: "owner", F1: 1}, {F0: "count", F1: 2}})),
		ledger.NodeParty(c.owner),
		ledger.NodeInt64(c.count),
	}
	return ledger.Payload{
		Code: ledger.CodeRef{Module: module, Name: "Counter"},
		Args: ledger.Value{Nodes: cm.ToList(nodes)},
	}
}

func choicePayload(name string, nodes []ledger.Node) ledger.Payload {
	return ledger.Payload{
		Code:   ledger.CodeRef{Module: module, Name: "Counter"},
		Choice: cm.Some(name),
		Args:   ledger.Value{Nodes: cm.ToList(nodes)},
	}
}

func emptyRecord() []ledger.Node {
	return []ledger.Node{ledger.NodeRecord(cm.ToList([]cm.Tuple[string, uint32]{}))}
}

func cidValue(cid string) ledger.Value {
	return ledger.Value{Nodes: cm.ToList([]ledger.Node{ledger.NodeContractID(cid)})}
}

type strs = cm.Result[cm.List[string], cm.List[string], string]

func parties(code contract.CodeRef, arg contract.Payload, f func(counter) []string) strs {
	if code.Module != module || code.Name != "Counter" {
		return cm.Err[strs]("unknown template " + code.Name)
	}
	c, err := decodeCounter(arg)
	if err != "" {
		return cm.Err[strs](err)
	}
	return cm.OK[strs](cm.ToList(f(c)))
}

func known(choice string) bool {
	return choice == "Increment" || choice == "IncrementOther" || choice == "Recur" || choice == "Archive" || choice == "MapOrder"
}

type valueResult = cm.Result[contract.ValueShape, contract.Value, string]

// The import's result and the export's are the same WIT type, but the bindings give them
// different Go shapes, so it is copied across.
func relay(r cm.Result[ledger.ValueShape, ledger.Value, string]) valueResult {
	if e := r.Err(); e != nil {
		return cm.Err[valueResult](*e)
	}
	return cm.OK[valueResult](*r.OK())
}

func init() {
	contract.Exports.Module = func() string { return module }
	contract.Exports.Version = func() string { return "1.0.0" }
	contract.Exports.Schema = func() cm.List[uint8] {
		b, _ := hex.DecodeString(schemaHex)
		return cm.ToList(b)
	}
	contract.Exports.Signatories = func(code contract.CodeRef, arg contract.Payload) strs {
		return parties(code, arg, func(c counter) []string { return []string{c.owner} })
	}
	contract.Exports.Observers = func(code contract.CodeRef, arg contract.Payload) strs {
		return parties(code, arg, func(counter) []string { return nil })
	}
	contract.Exports.Controllers = func(code contract.CodeRef, arg contract.Payload, choice string, _ contract.Payload) strs {
		if !known(choice) {
			return cm.Err[strs]("unknown choice " + choice)
		}
		return parties(code, arg, func(c counter) []string { return []string{c.owner} })
	}
	contract.Exports.ChoiceObservers = func(code contract.CodeRef, arg contract.Payload, choice string, _ contract.Payload) strs {
		if !known(choice) {
			return cm.Err[strs]("unknown choice " + choice)
		}
		return parties(code, arg, func(counter) []string { return nil })
	}
	contract.Exports.Consuming = func(code contract.CodeRef, choice string) cm.Result[string, bool, string] {
		type r = cm.Result[string, bool, string]
		if code.Module != module || code.Name != "Counter" || !known(choice) {
			return cm.Err[r]("unknown choice " + choice)
		}
		return cm.OK[r](choice == "Increment" || choice == "Archive")
	}
	contract.Exports.Precond = func(code contract.CodeRef, arg contract.Payload) cm.Result[string, struct{}, string] {
		type r = cm.Result[string, struct{}, string]
		c, err := decodeCounter(arg)
		if err != "" {
			return cm.Err[r](err)
		}
		if c.count < 0 {
			return cm.Err[r]("count must be >= 0")
		}
		return cm.OK[r](struct{}{})
	}
	contract.Exports.Agreement = func(code contract.CodeRef, arg contract.Payload) cm.Result[contract.OptionStringShape, cm.Option[string], string] {
		type r = cm.Result[contract.OptionStringShape, cm.Option[string], string]
		return cm.OK[r](cm.None[string]())
	}
	contract.Exports.ExerciseChoice = func(code contract.CodeRef, cid string, arg contract.Payload, choice string, carg contract.Payload) valueResult {
		c, err := decodeCounter(arg)
		if err != "" {
			return cm.Err[valueResult](err)
		}
		switch choice {
		case "Increment":
			// Go wraps silently on overflow; the Rust guest's Int traps. Checked by hand.
			if c.count == 1<<63-1 {
				ledger.Abort("attempt to add with overflow")
			}
			return cm.OK[valueResult](cidValue(ledger.Create(encodeCounter(counter{c.owner, c.count + 1}))))
		case "IncrementOther":
			o, ok := field(carg.Args, "other")
			if !ok || o.ContractID() == nil {
				return cm.Err[valueResult]("other: expected a contract id")
			}
			return relay(ledger.Exercise(*o.ContractID(), "Increment", choicePayload("Increment", emptyRecord())))
		case "Recur":
			child := ledger.Create(encodeCounter(c))
			return relay(ledger.Exercise(child, "Recur", choicePayload("Recur", emptyRecord())))
		case "MapOrder":
			// A probe, not part of the counter: ranges over a Go map and fails with the order
			// it saw, so two runs can be compared. Go leaves the order unspecified.
			m := map[string]int{}
			for _, k := range []string{"a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"} {
				m[k] = 1
			}
			order := ""
			for k := range m {
				order += k
			}
			return cm.Err[valueResult]("map order " + order)
		case "Archive":
			return cm.OK[valueResult](ledger.Value{Nodes: cm.ToList([]ledger.Node{ledger.NodeUnit()})})
		}
		return cm.Err[valueResult]("unknown choice " + choice)
	}
	noIface := func() string { return "this package declares no interfaces" }
	contract.Exports.InstanceView = func(contract.CodeRef, contract.CodeRef, contract.Payload) valueResult {
		return cm.Err[valueResult](noIface())
	}
	contract.Exports.InstanceMethod = func(contract.CodeRef, contract.CodeRef, string, contract.Payload, contract.Value) valueResult {
		return cm.Err[valueResult](noIface())
	}
	contract.Exports.InterfaceConsuming = func(contract.CodeRef, string) cm.Result[string, bool, string] {
		return cm.Err[cm.Result[string, bool, string]](noIface())
	}
	contract.Exports.InterfaceControllers = func(contract.CodeRef, uint32, string, contract.Value) strs {
		return cm.Err[strs](noIface())
	}
	contract.Exports.InterfaceChoiceObservers = func(contract.CodeRef, uint32, string, contract.Value) strs {
		return cm.Err[strs](noIface())
	}
	contract.Exports.InterfaceExercise = func(contract.CodeRef, string, uint32, string, contract.Value) valueResult {
		return cm.Err[valueResult](noIface())
	}
}

func main() {}
