// A counter, as close to the Rust guest's logic as JS allows without bindings.
const counters = [];
export function precond(count) { return count >= 0 ? 1 : 0; }
export function increment(count) {
  if (count >= 9007199254740991) throw new Error('count past Number.MAX_SAFE_INTEGER');
  return count + 1;
}
export function signatory(ownerIndex) { return ownerIndex; }
