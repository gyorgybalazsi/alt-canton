SELECT in.offset AS seq, index AS action_index, record::tb(out) AS root_kind,
       out.contract_id ?? out.choice_name AS root_is,
       out->consequence->created.contract_id AS consequence
FROM action
ORDER BY seq, action_index
