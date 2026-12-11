INSERT INTO "post_tags" ("post_id", "tag_id", "position") VALUES
(1,1,1),
(1,2,2),
(2,3,1),
(2,4,2),
(3,5,1),
(3,6,2),
(4,6,1),
(5,1,2),
(5,2,1),
(6,10,1),
(7,1,2),
(7,11,1),
(8,10,1),
(9,10,1),
(10,10,1),
(11,1,0);
INSERT INTO "settings" ("key", "value_json", "updated_at") VALUES
('multilang','"by_lang"',1788264000000),
('origin','"https://blog.test"',1788264000000),
('site_description','"Short notes on writing, reading and small tools."',1788264000000),
('site_footer','"Notes are free to quote with a link back."',1788264000000),
('site_lang','"en"',1788264000000),
('site_languages','["en","vi"]',1788264000000),
('site_per_page','5',1788264000000),
('site_title','"Plum Notes"',1788264000000);
INSERT INTO "plugins" ("id", "enabled", "disabled_reason", "updated_at") VALUES
('weekly-backup',1,NULL,1);
INSERT INTO "tag_counts" ("tag_id", "lang", "posts") VALUES
(1,'en',4),
(2,'en',2),
(3,'en',1),
(4,'en',1),
(5,'en',1),
(6,'en',2),
(10,'en',3),
(10,'vi',1),
(11,'en',1);
INSERT INTO "listing" ("grp", "lang", "post_id", "pinned", "published_at", "author_id", "series_id", "series_position", "native") VALUES
(1,'en',1,1,1795176000000,1,NULL,NULL,1),
(2,'en',2,0,1790942400000,1,NULL,NULL,1),
(3,'en',3,0,1786708800000,1,NULL,NULL,1),
(4,'en',4,0,1784548800000,1,NULL,NULL,1),
(5,'en',5,0,1777809600000,1,NULL,NULL,1),
(6,'en',6,0,1770811200000,1,NULL,NULL,1),
(7,'en',7,0,1762689600000,1,NULL,NULL,1),
(8,'en',8,0,1755259200000,1,NULL,NULL,1),
(9,'en',9,0,1748779200000,1,NULL,NULL,1),
(9,'vi',10,0,1748606400000,1,NULL,NULL,1),
(901,'en',11,0,5,1,NULL,NULL,1);
