"""Tạo testdata/encrypted-rc4.pdf (RC4 128-bit, R3) để test mở PDF có mật khẩu (WO-7a).
Mật khẩu mở: abc123. Mật khẩu chủ: owner. Chạy: python gen_encrypted.py"""
import hashlib, os, struct

PAD = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")

def rc4(key, data):
    s = list(range(256)); j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) % 256
        s[i], s[j] = s[j], s[i]
    i = j = 0; out = bytearray()
    for b in data:
        i = (i + 1) % 256; j = (j + s[i]) % 256
        s[i], s[j] = s[j], s[i]
        out.append(b ^ s[(s[i] + s[j]) % 256])
    return bytes(out)

def pad(pw): return (pw + PAD)[:32]

user, owner = b"abc123", b"owner"
fid = bytes.fromhex("00112233445566778899AABBCCDDEEFF")
P = -4
n = 16

d = hashlib.md5(pad(owner)).digest()
for _ in range(50): d = hashlib.md5(d).digest()
okey = d[:n]
O = rc4(okey, pad(user))
for i in range(1, 20): O = rc4(bytes(b ^ i for b in okey), O)

d = hashlib.md5(pad(user) + O + struct.pack("<i", P) + fid).digest()
for _ in range(50): d = hashlib.md5(d[:n]).digest()
key = d[:n]

U = rc4(key, hashlib.md5(PAD + fid).digest())
for i in range(1, 20): U = rc4(bytes(b ^ i for b in key), U)
U = U + b"\x00" * 16

def okey_for(num):
    return hashlib.md5(key + struct.pack("<I", num)[:3] + b"\x00\x00").digest()[:min(n + 5, 16)]

content = b"BT /F1 24 Tf 72 700 Td (Hello) Tj ET"
enc_content = rc4(okey_for(4), content)
hexs = lambda b: "<" + b.hex().upper() + ">"

objs = {
    1: b"<< /Type /Catalog /Pages 2 0 R >>",
    2: b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    3: b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 6 0 R >> >> >>",
    4: b"<< /Length %d >>\nstream\n" % len(enc_content) + enc_content + b"\nendstream",
    5: ("<< /Filter /Standard /V 2 /R 3 /Length 128 /P %d /O %s /U %s >>" % (P, hexs(O), hexs(U))).encode(),
    6: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
}
out = bytearray(b"%PDF-1.4\n"); offs = {}
for num in sorted(objs):
    offs[num] = len(out)
    out += b"%d 0 obj\n" % num + objs[num] + b"\nendobj\n"
xref = len(out)
out += b"xref\n0 7\n0000000000 65535 f \n"
for num in range(1, 7): out += b"%010d 00000 n \n" % offs[num]
out += ("trailer\n<< /Size 7 /Root 1 0 R /Encrypt 5 0 R /ID [%s %s] >>\nstartxref\n%d\n%%%%EOF\n" % (hexs(fid), hexs(fid), xref)).encode()
open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "encrypted-rc4.pdf"), "wb").write(out)
print("ok", len(out))
