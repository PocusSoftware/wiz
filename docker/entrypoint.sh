#!/bin/sh
# MODE=password | key | ftp | rdp
set -e
if [ -f /keys/authorized_keys ]; then
  install -o tester -g tester -m 600 /keys/authorized_keys /home/tester/.ssh/authorized_keys
fi
# Docker socket group access (for remote container management tests)
if [ -S /var/run/docker.sock ]; then
  gid=$(stat -c %g /var/run/docker.sock)
  getent group "$gid" >/dev/null || addgroup -g "$gid" dockersock
  adduser tester "$(getent group "$gid" | cut -d: -f1)"
fi
if [ "$MODE" = "ftp" ]; then
  # A server with FTP instead of SFTP: no sftp subsystem, vsftpd on port 21.
  sed -i '/^Subsystem/d' /etc/ssh/sshd_config
  vsftpd -obackground=YES -oseccomp_sandbox=NO /etc/vsftpd/vsftpd.conf
fi
if [ "$MODE" = "rdp" ]; then
  # xrdp with a self-signed certificate and openbox on a blue background, next to sshd for
  # tunnelled tests.
  openssl req -x509 -newkey rsa:2048 -nodes -days 365 -subj /CN=wiz-rdp \
    -keyout /etc/xrdp/key.pem -out /etc/xrdp/cert.pem 2>/dev/null
  printf '#!/bin/sh\nxsetroot -solid "#336699"\nexec openbox\n' >/etc/xrdp/startwm.sh && chmod +x /etc/xrdp/startwm.sh
  rm -f /var/run/xrdp-sesman.pid /var/run/xrdp.pid /tmp/.X*-lock /tmp/.X11-unix/X*
  xrdp-sesman
  xrdp
fi
if [ "$MODE" = "key" ]; then
  # alpine locks accounts without password hash for sshd; set a random one
  echo "tester:$(head -c16 /dev/urandom | base64)" | chpasswd
  PA=no
else
  PA=yes
fi
# Forwarding on, so the password server can be a jump host to the others, and X11 for -X.
exec /usr/sbin/sshd -D -e -o AllowTcpForwarding=yes -o X11Forwarding=yes \
  -o PasswordAuthentication=$PA -o KbdInteractiveAuthentication=$PA \
  -o PubkeyAuthentication=$([ "$MODE" = key ] && echo yes || echo no)
