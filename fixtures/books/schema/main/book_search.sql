CREATE VIRTUAL TABLE book_search USING fts5(title, body, tokenize = "porter ascii");
