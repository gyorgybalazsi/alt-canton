SELECT record::tb(in) AS node, in.contract_id ?? in.choice_name AS what,
       record::tb(id) AS role, out.party_id AS party
FROM signatory, observer, acted, choice_observer
ORDER BY what, role
