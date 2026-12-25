CREATE TABLE session_v2 (id text PRIMARY KEY, parent_id text, fork_session_id text, directory text NOT NULL, title text, time_created integer NOT NULL, time_updated integer NOT NULL, time_archived integer);
CREATE TABLE session_message (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, seq integer NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL, UNIQUE (session_id, seq));
CREATE TABLE session_part (message_id text NOT NULL, session_id text NOT NULL, ordinal integer NOT NULL, type text NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL, PRIMARY KEY (message_id, ordinal));
INSERT INTO session_v2 VALUES ('ses_1',NULL,NULL,'/work/demo','Fix the parser',1767225600000,1767225660000,NULL);
INSERT INTO session_message VALUES ('msg_1','ses_1','user',1,1767225601000,1767225601000,'{"text":"Fix the parser"}');
INSERT INTO session_message VALUES ('msg_2','ses_1','synthetic',2,1767225601500,1767225601500,'{"text":"Injected reminder"}');
INSERT INTO session_message VALUES ('msg_3','ses_1','assistant',3,1767225602000,1767225603000,'{"content":[]}');
INSERT INTO session_part VALUES ('msg_3','ses_1',0,'reasoning',1767225602000,1767225602000,'{"type":"reasoning","text":"thinking"}');
INSERT INTO session_part VALUES ('msg_3','ses_1',1,'text',1767225603000,1767225603000,'{"type":"text","text":"The parser is fixed."}');
