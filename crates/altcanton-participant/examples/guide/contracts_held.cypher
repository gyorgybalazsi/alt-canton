MATCH (c:Created)
RETURN c.contract_id AS contract, c.template_module AS module,
       c.template_name AS template,
       NOT EXISTS { (c)<-[:CONSUMES]-() } AS active,
       c{.*} AS properties
ORDER BY c.offset
