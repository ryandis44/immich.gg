-- Read from the file when a video is first shared; cleared by sync when the asset changes.
ALTER TABLE assets
    ADD COLUMN h264 boolean,
    ADD COLUMN copy_bytes bigint;
