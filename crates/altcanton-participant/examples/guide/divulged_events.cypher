MATCH (n:Exercised|Fetched) WHERE NOT EXISTS { (n)-[:TARGET]->() }
RETURN n.offset AS seq, labels(n)[0] AS kind, n{.*} AS properties
