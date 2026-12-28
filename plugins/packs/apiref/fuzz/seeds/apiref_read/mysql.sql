/*!40101 SET NAMES utf8mb4 */;
DROP TABLE IF EXISTS `stock`;
CREATE TABLE `stock` (
  `id` int unsigned NOT NULL AUTO_INCREMENT,
  `sku` varchar(20) CHARACTER SET ascii COLLATE ascii_bin NOT NULL COMMENT 'The code of the \'thing\'',
  `count` int NOT NULL DEFAULT '0',
  `kind` enum('a','b') DEFAULT NULL,
  `changed` timestamp NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  `shop_id` int NOT NULL,
  PRIMARY KEY (`id`),
  UNIQUE KEY `sku` (`sku`),
  KEY `by_kind` (`kind`,`count`),
  CONSTRAINT `stock_shop` FOREIGN KEY (`shop_id`) REFERENCES `shop` (`id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='The things in a shop';
DELIMITER ;;
CREATE TRIGGER `t` BEFORE INSERT ON `stock` FOR EACH ROW BEGIN
  SET NEW.count = 1;
END ;;
DELIMITER ;
/*!50001 CREATE VIEW `low_stock` AS select `id` from `stock` where `count` < 5 */;
