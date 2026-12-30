CREATE VIEW quick_recipe AS SELECT id, title, minutes FROM recipe WHERE minutes <= 30;
