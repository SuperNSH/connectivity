from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/generate_204")
        else:
            self.send_response(204)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()


ThreadingHTTPServer(("127.0.0.1", 8765), Handler).serve_forever()
