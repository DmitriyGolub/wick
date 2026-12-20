import http.server, json, re, sys, time, urllib.request, urllib.error

port, upstream, log_path = int(sys.argv[1]), sys.argv[2].rstrip("/"), sys.argv[3]
drop_foreign_tools = "drop" in sys.argv[4:]
BODIES = "bodies" in sys.argv[4:]

def last_number(text, *names):
    values = [int(match) for name in names for match in re.findall(rf'"{name}"\s*:\s*(\d+)', text)]
    return max(values) if values else 0

def usage(text):
    return {
        "input": last_number(text, "prompt_tokens", "input_tokens"),
        "cached": last_number(text, "cached_tokens", "cache_read_input_tokens"),
        "cache_write": last_number(text, "cache_creation_input_tokens", "cache_write_tokens"),
        "output": last_number(text, "completion_tokens", "output_tokens"),
    }

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *arguments):
        pass

    def forward(self, body=None):
        if body and drop_foreign_tools:
            data = json.loads(body)
            if "tools" in data:
                data["tools"] = [tool for tool in data["tools"] if tool.get("type") == "function"]
                body = json.dumps(data).encode()
        headers = {key: value for key, value in self.headers.items() if key.lower() not in ("host", "content-length", "accept-encoding")}
        started = time.time()
        first_byte = None
        request = urllib.request.Request(upstream + self.path, data=body, method=self.command, headers=headers)
        try:
            response = urllib.request.urlopen(request, timeout=600)
        except urllib.error.HTTPError as error:
            response = error
        received, captured = 0, []
        self.send_response(response.status if hasattr(response, "status") else response.code)
        for key, value in response.headers.items():
            if key.lower() not in ("transfer-encoding", "connection", "content-length", "content-encoding"):
                self.send_header(key, value)
        self.send_header("Transfer-Encoding", "chunked")
        self.send_header("Connection", "close")
        self.end_headers()
        while chunk := response.read1(65536) if hasattr(response, "read1") else response.read(65536):
            if first_byte is None:
                first_byte = time.time() - started
            received += len(chunk)
            captured.append(chunk)
            self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
            self.wfile.flush()
        self.wfile.write(b"0\r\n\r\n")
        if body and BODIES:
            with open(log_path + ".bodies", "a") as bodies:
                bodies.write(body.decode("utf-8", "replace") + "\n")
        if body:
            with open(log_path, "a") as log:
                log.write(json.dumps({"path": self.path, "sent": len(body), "received": received, "first_byte_ms": int((first_byte or 0) * 1000), "total_ms": int((time.time() - started) * 1000), **usage(b"".join(captured).decode("utf-8", "replace"))}) + "\n")

    def do_GET(self):
        self.forward()

    def do_POST(self):
        self.forward(self.rfile.read(int(self.headers.get("Content-Length", 0))))

http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
