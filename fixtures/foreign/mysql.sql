-- Synthetic MySQL 8 dump (mysqldump style) covering the constructs the converter maps.
/*!40101 SET NAMES utf8mb4 */;
SET FOREIGN_KEY_CHECKS = 0;
DROP TABLE IF EXISTS `customer`;
CREATE TABLE `customer` (
  `id` int unsigned NOT NULL AUTO_INCREMENT COMMENT 'Customer id',
  `email` varchar(255) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL,
  `name` varchar(100) NOT NULL DEFAULT '',
  `active` tinyint(1) NOT NULL DEFAULT '1',
  `tier` enum('free','pro','team') NOT NULL DEFAULT 'free',
  `flags` set('beta','vip') DEFAULT NULL,
  `born` year DEFAULT NULL,
  `balance` decimal(12,2) NOT NULL DEFAULT '0.00',
  `score` double DEFAULT NULL,
  `prefs` json DEFAULT NULL,
  `created_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at` timestamp NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  `full_name` varchar(201) GENERATED ALWAYS AS (concat(`name`, ' ', `email`)) STORED,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_email` (`email`),
  KEY `idx_name` (`name`(20)),
  FULLTEXT KEY `ft_name` (`name`,`email`),
  CONSTRAINT `chk_prefs` CHECK (json_valid(`prefs`))
) ENGINE=InnoDB AUTO_INCREMENT=42 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='People who buy';
CREATE TABLE `order` (
  `id` bigint NOT NULL AUTO_INCREMENT,
  `customer_id` int unsigned NOT NULL,
  `total` decimal(12,2) NOT NULL,
  `status` varchar(20) NOT NULL DEFAULT 'new',
  `placed_on` date DEFAULT (curdate()),
  `ip` varbinary(16) DEFAULT NULL,
  `location` point DEFAULT NULL,
  PRIMARY KEY (`id`),
  KEY `idx_name` (`status`),
  KEY `fk_order_customer` (`customer_id`),
  CONSTRAINT `fk_order_customer` FOREIGN KEY (`customer_id`) REFERENCES `customer` (`id`) ON DELETE CASCADE ON UPDATE RESTRICT,
  CONSTRAINT `order_chk_total` CHECK ((`total` >= 0))
) ENGINE=InnoDB;
ALTER TABLE `order` ADD COLUMN `note` text COMMENT 'Free text';
CREATE UNIQUE INDEX `uk_order_customer_status` ON `order` (`customer_id`, `status`);
CREATE VIEW `big_orders` AS SELECT `id`, `total` FROM `order` WHERE `total` > 1000;
CREATE TRIGGER `order_bi` BEFORE INSERT ON `order` FOR EACH ROW SET NEW.status = 'new';
INSERT INTO `customer` (`email`) VALUES ('a@example.com');
SET FOREIGN_KEY_CHECKS = 1;
DELIMITER ;;
CREATE TRIGGER `customer_bu` BEFORE UPDATE ON `customer` FOR EACH ROW BEGIN
  IF NEW.name = '' THEN SET NEW.name = 'n/a'; END IF;
END ;;
DELIMITER ;
CREATE TABLE `after_trigger` (`id` int);
