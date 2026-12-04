DELETE FROM audit_event_types WHERE name IN (
    'visitor_document_created', 'visitor_document_updated', 'visitor_document_published');
DELETE FROM role_permissions WHERE permission_key = 'visitor_documents.manage';
DELETE FROM permissions WHERE key = 'visitor_documents.manage';
DROP TRIGGER visitor_document_versions_immutable ON visitor_document_versions;
DROP FUNCTION visitor_document_versions_are_immutable();
DROP TABLE visitor_document_versions;
DROP TABLE visitor_documents;
