SELECT id, ->(action, consequence, target, consumes, signatory, observer, acted, choice_observer)->? AS points_to
FROM transaction, created, exercised, fetched
