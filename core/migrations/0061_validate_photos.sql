ALTER TABLE outbox VALIDATE CONSTRAINT outbox_event_type_check;
ALTER TABLE blobs VALIDATE CONSTRAINT blobs_size_bytes_check;
