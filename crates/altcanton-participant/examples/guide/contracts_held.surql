SELECT contract_id AS contract, template_module AS module,
       template_name AS template,
       array::len(<-consumes) = 0 AS active,
       arguments
FROM created
ORDER BY offset
