SELECT offset AS seq, record::tb(id) AS kind, *
FROM exercised, fetched WHERE array::len(->target) = 0
