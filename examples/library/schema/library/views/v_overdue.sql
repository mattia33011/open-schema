CREATE VIEW library.v_overdue AS
  SELECT l.id, b.title, m.full_name, l.borrowed_on
  FROM library.loan l JOIN library.book b ON b.id = l.book_id JOIN library.member m ON m.id = l.member_id
  WHERE l.returned_on IS NULL AND l.borrowed_on < CURRENT_DATE - 30;
