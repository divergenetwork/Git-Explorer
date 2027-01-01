# Sourced by the checks, by root: git's server of `check-server.py`, with a
# certificate that is trusted here, and ready once this has ended.
mkdir -p /srv/git /check-tls
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=localhost -addext subjectAltName=DNS:localhost -keyout /check-tls/key -out /check-tls/certificate 2> /dev/null
cat /check-tls/certificate >> /etc/ssl/certs/ca-certificates.crt
python3 "$1" /check-tls/certificate /check-tls/key &
until python3 -c 'import socket; socket.create_connection(("localhost", 8443))' 2> /dev/null; do sleep 0.1; done
