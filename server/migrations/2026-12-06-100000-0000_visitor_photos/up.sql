-- The security photo (#256, part 3). A kiosk takes one when a visitor signs
-- in only where it is set to, and only while the document named by
-- [visitors] photo_notice is current, so nobody is photographed at a kiosk
-- that has not told them. A security record, separate from image consent.

ALTER TABLE visitor_kiosks ADD COLUMN take_photo BOOLEAN NOT NULL DEFAULT false;

-- How the photo went, on a visit at a kiosk that takes them; NULL at one
-- that does not. The photo itself, when taken, is in visit_media, sealed.
ALTER TABLE visits ADD COLUMN photo_status TEXT
    CHECK (photo_status IN ('taken', 'denied', 'unavailable'));
