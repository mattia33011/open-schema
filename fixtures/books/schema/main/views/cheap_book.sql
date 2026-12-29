-- @note for the home page
CREATE VIEW cheap_book AS
  SELECT isbn,  title   -- two spaces
  FROM book WHERE price < 5;
