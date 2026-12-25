CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT NOT NULL, created_at INTEGER NOT NULL, last_activity_at INTEGER NOT NULL, title TEXT, main_chain_id INTEGER, hidden INTEGER NOT NULL DEFAULT 0);
CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, node_id INTEGER NOT NULL, parent_node_id INTEGER, chat_message TEXT NOT NULL, created_at INTEGER NOT NULL, UNIQUE (session_id, node_id));
INSERT INTO sessions VALUES ('brisk-otter','/work/demo',1767225600,1767225660,'Fix the parser',2,0);
INSERT INTO sessions VALUES ('calm-heron','/work/demo',1767225600,1767225670,'Hidden',NULL,1);
INSERT INTO message_nodes (session_id,node_id,parent_node_id,chat_message,created_at) VALUES ('brisk-otter',0,NULL,'{"role":"user","content":"Generated context"}',1767225601);
INSERT INTO message_nodes (session_id,node_id,parent_node_id,chat_message,created_at) VALUES ('brisk-otter',1,0,'{"role":"user","content":"Fix the parser","metadata":{"is_user_input":true}}',1767225601);
INSERT INTO message_nodes (session_id,node_id,parent_node_id,chat_message,created_at) VALUES ('brisk-otter',2,1,'{"role":"assistant","content":"The parser is fixed."}',1767225602);
INSERT INTO message_nodes (session_id,node_id,parent_node_id,chat_message,created_at) VALUES ('brisk-otter',3,1,'{"role":"assistant","content":"Abandoned branch"}',1767225602);
