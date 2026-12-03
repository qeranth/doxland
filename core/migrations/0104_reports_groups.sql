ALTER TABLE reports ADD COLUMN group_id uuid REFERENCES groups (group_id) ON DELETE CASCADE;
ALTER TABLE reports ADD COLUMN group_evidence bytea
    CHECK (group_evidence IS NULL OR (substr(group_evidence, 1, 4) = '\x44585331'::bytea
                                      AND octet_length(group_evidence) BETWEEN 111 AND 335919));
ALTER TABLE reports
    DROP CONSTRAINT reports_reason_check,
    ADD CONSTRAINT reports_reason_check
        CHECK (reason IN ('spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal',
                          'other', 'impersonation', 'inappropriate', 'targeting')) NOT VALID,
    DROP CONSTRAINT reports_target,
    ADD CONSTRAINT reports_target CHECK (
        num_nonnulls(paste_id, collection_id, target_user_id, conv_id, crew_id, group_id) = 1
        AND (collection_id IS NULL OR collection_id ~ '^[0-9A-Za-z]{12}$')
        AND (comment_id IS NULL OR paste_id IS NOT NULL)
        AND (att_id IS NULL OR (paste_id IS NOT NULL AND comment_id IS NULL))
        AND (target_user_id IS NULL OR reason IN ('harassment', 'spam', 'impersonation', 'other'))
        AND (conv_id IS NULL OR (reason IN ('harassment', 'spam', 'illegal', 'other') AND evidence_sealed IS NOT NULL))
        AND (evidence_sealed IS NULL OR conv_id IS NOT NULL)
        AND (group_id IS NULL OR (reason IN ('harassment', 'spam', 'illegal', 'targeting', 'other')
                                  AND group_evidence IS NOT NULL))
        AND (group_evidence IS NULL OR group_id IS NOT NULL)
        AND (crew_id IS NULL OR reason IN ('spam', 'harassment', 'impersonation', 'inappropriate', 'targeting', 'other'))
        AND (reason <> 'impersonation' OR target_user_id IS NOT NULL OR crew_id IS NOT NULL)
        AND (reason <> 'inappropriate' OR crew_id IS NOT NULL)
        AND (reason <> 'targeting' OR crew_id IS NOT NULL OR group_id IS NOT NULL)
    ) NOT VALID;
