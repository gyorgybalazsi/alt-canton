MATCH (n) WHERE NOT n:Counter
OPTIONAL MATCH (n)-[r]->(m) WHERE NOT m:Counter
RETURN n, r, m
