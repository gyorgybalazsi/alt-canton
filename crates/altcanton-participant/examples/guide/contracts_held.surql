SELECT contract_id AS contract, template_module AS module,
       template_name AS template,
       array::len(<-consumes) = 0 AS active,
       create_arguments
FROM created
ORDER BY offset
