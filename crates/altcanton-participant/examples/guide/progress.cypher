MATCH (c:Counter {name:'applied_seq'}) RETURN c.value - 1 AS applied_through
