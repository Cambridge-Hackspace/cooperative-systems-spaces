DELETE FROM visit_media WHERE kind = 'photo';
ALTER TABLE visits DROP COLUMN photo_status;
ALTER TABLE visitor_kiosks DROP COLUMN take_photo;
