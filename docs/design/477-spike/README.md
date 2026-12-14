# Sizing spikes for issue #477

Throwaway models, kept only so the design's section 6.1 comparison can be read and rerun. They are
not the design's model: one contract, honest participants, a global message log.

- `Confirm.tla` and `Confirm.cfg`: TLA+.
  `java -XX:+UseParallelGC -cp tla2tools.jar tlc2.TLC -workers 4 -deadlock Confirm.tla`
  (`tla2tools.jar` 1.7.4).
- `confirm.qnt`: the same model in Quint 0.35.0.
  `quint run confirm.qnt --invariant Safety --max-samples 20000 --max-steps 40` (simulator) or
  `quint verify confirm.qnt --backend=tlc --invariant Safety` (exhaustive, through TLC).

Both exhaustive runs find 45,953,485 distinct states and no error.
