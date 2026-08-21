MATCH (t:Transaction)-[a:ACTION]->(root)
OPTIONAL MATCH (root)-[c:CONSEQUENCE]->(child)
RETURN t.offset AS seq, a.index AS action_index, labels(root)[0] AS root_kind,
       coalesce(root.contract_id, root.choice_name) AS root_is,
       child.contract_id AS consequence
ORDER BY seq, action_index
