// The arithmetic and string core of the counter, in AssemblyScript, with i64 counts.
export function increment(count: i64): i64 {
  if (count == i64.MAX_VALUE) abort("attempt to add with overflow");
  return count + 1;
}
export function precond(count: i64): bool { return count >= 0; }
export function signatory(owner: string): string { return owner; }
