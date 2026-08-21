MATCH (n)-[r:SIGNATORY|OBSERVER|ACTED|CHOICE_OBSERVER]->(p:Party)
RETURN labels(n)[0] AS node, coalesce(n.contract_id, n.choice_name) AS what,
       type(r) AS role, p.party_id AS party
ORDER BY what, role
