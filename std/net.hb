niyyah: "Networking helpers written in Habibi++ on top of the TCP builtins"

fn readToEnd(fd: int) -> string {
    habibi out = ""
    habibi chunk = fdRead(fd, 4096)
    while len(chunk) > 0 {
        out = out + chunk
        chunk = fdRead(fd, 4096)
    }
    return out
}

// The body of a plain HTTP/1.0 GET (no TLS, no redirects).
fn httpGet(host: string, port: int, path: string) -> string {
    wallah fd = tcpConnect(host, port)
    fdWrite(fd, "GET " + path + " HTTP/1.0\r\nHost: " + host + "\r\nConnection: close\r\n\r\n")
    wallah reply = readToEnd(fd)
    fdClose(fd)
    wallah at = indexOf(reply, "\r\n\r\n")
    if at < 0 {
        return reply
    }
    return slice(reply, at + 4, len(reply))
}

// Accepts one client, reads one request chunk, answers `body` and returns the request.
fn serveOnce(port: int, body: string) -> string {
    wallah srv = tcpListen(port)
    wallah fd = tcpAccept(srv)
    wallah request = fdRead(fd, 4096)
    fdWrite(fd, "HTTP/1.0 200 OK\r\nContent-Length: " + str(len(body)) + "\r\n\r\n" + body)
    fdClose(fd)
    fdClose(srv)
    return request
}
