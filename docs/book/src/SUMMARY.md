# Summary

[Introduction](introduction.md)
[Motivation](motivation.md)

# Guide

- [Getting started](guide/getting-started.md)
- [Write your first contract](guide/first-contract.md)
- [Running the demos](guide/demos.md)
- [Watching a running network](guide/observing.md)

# Concepts

- [alt-canton and Canton](concepts/canton.md)
- [The Canton ledger model](concepts/ledger-model.md)
- [The ledger as a graph](concepts/graph-store.md)
- [Smart contracts in WASM](concepts/contracts.md)

# Architecture

- [Overview](architecture/overview.md)
- [Life of a transaction](architecture/transaction-lifecycle.md)
- [Hashes, views and the wire](architecture/hashing.md)

# Features

- [Several synchronizers](pieces/several-synchronizers.md)
- [Reassignment between synchronizers](pieces/reassignment.md)
- [The topology ledger](pieces/topology.md)
- [Allocating parties at runtime](pieces/party-allocation.md)
- [Uploading packages at runtime](pieces/package-upload.md)
- [Order-time conflicts](pieces/order-time-conflicts.md)
- [Party keys and signing](pieces/party-keys.md)
- [Multi-host parties](pieces/multi-host-parties.md)
- [Ordering on Solana](pieces/solana-ordering.md)
- [Reading the ledger](pieces/read-api.md)
- [ACS commitments](pieces/acs-commitments.md)
- [Pruning a participant's history](pieces/pruning.md)
- [Using a contract you do not see](pieces/explicit-disclosure.md)
- [Authentication and authorization](pieces/authentication.md)
- [Interfaces](pieces/interfaces.md)
- [Upgrading packages](pieces/upgrading.md)

# Theory

- [Precise models over analogies](theory/method.md)
- [Why we call it an event graph](theory/event-graph.md)
- [Why local validation is enough](theory/local-validation.md)
- [What the protocol guarantees](theory/protocol-guarantees.md)
- [Who stands behind a party id](theory/parties.md)
- [What Daml's Update monad guarantees](theory/update-monad.md)
- [How contracts tell the time](theory/ledger-time.md)
- [How the contract language meets the Daml paper](theory/daml-paper.md)
- [What the proofs prove](theory/formal-verification.md)
- [What the model checks](theory/protocol-model.md)

# Reference

- [Contract language](reference/contract-language.md)
- [Command line](reference/command-line.md)
- [Glossary](reference/glossary.md)
- [Code map](architecture/crates.md)
