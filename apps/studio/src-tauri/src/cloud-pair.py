import pathlib
import socket
import ssl
import sys

ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.minimum_version = ssl.TLSVersion.TLSv1_3
ctx.load_cert_chain("tls.pem", "tls.key")
ctx.load_verify_locations("studio.pem")
ctx.verify_mode = ssl.CERT_REQUIRED
cert = ssl.PEM_cert_to_DER_cert(pathlib.Path("tls.pem").read_text())
token = pathlib.Path("token").read_bytes().strip()
with socket.create_server((sys.argv[1], int(sys.argv[2]))) as server:
    print(server.getsockname()[1], flush=True)
    while True:
        conn, _ = server.accept()
        with conn:
            conn.settimeout(5)
            try:
                conn.sendall(b"BT01" + len(cert).to_bytes(2, "big") + cert)
                with ctx.wrap_socket(conn, server_side=True) as tls:
                    tls.sendall(token)
                    if tls.recv(1) == b"1":
                        break
            except OSError:
                continue
