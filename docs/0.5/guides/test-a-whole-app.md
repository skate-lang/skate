# Test a whole app

A test builds what it needs: there's no test context handed to it. For a database, `Database.configure('sqlite::memory:')` gives each test a fresh, private one, and shared setup (the schema, a context for calling handlers) lives in ordinary helper functions.
