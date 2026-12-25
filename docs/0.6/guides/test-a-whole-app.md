# Test a whole app

A test builds what it needs, because Skate gives it no test context. For a database, use `Database.configure('sqlite::memory:')`, which gives each test a new, private one. Put shared setup (the schema, a context for calling handlers) in ordinary helper functions.
