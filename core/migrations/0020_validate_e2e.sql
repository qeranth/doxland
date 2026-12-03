ALTER TABLE comments
    VALIDATE CONSTRAINT comments_body_check,
    VALIDATE CONSTRAINT comments_envelope;
ALTER TABLE reports VALIDATE CONSTRAINT reports_review_token;
