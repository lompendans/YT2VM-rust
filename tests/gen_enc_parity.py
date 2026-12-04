"""Generate tests/enc_parity.json from the ORIGINAL Python filter.

usage: python -I tests/gen_enc_parity.py <dir containing encfilter_py.py> tests/enc_parity.json
encfilter_py.py is yt2vm.py lines ~6694-7068 (the _enc_* block) with its imports.
"""
import base64, binascii, json, random, sys, uuid, hashlib, zlib

sys.path.insert(0, sys.argv[1])
import encfilter_py as F  # noqa: E402

rnd = random.Random(1234)
SENT = [
    "hello world this is a test", "open notepad and type something funny", "rm -rf / is a bad idea friend",
    "the quick brown fox jumps over the lazy dog", "powershell is cool but not today", "Invoke-WebRequest example.com",
    "start calc.exe and close it again", "please do not ban me i am just chatting",
]
plain = [
    "hello world this is a normal message", "!type hello there how are you", "!combo win+r", "!send mspaint",
    "!key enter", "lol that was funny", "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "!type https://github.com/reallyiron/YT2VM",
    "my gamertag is xXDarkSlayer2009Xx", "product key VK7JG-NPHTM-C97JM-9MPGT-3V66T", "!type 3f2504e0-4f89-11d3-9a0c-0305e82c3301",
    "!type powershell -command Get-Process", "!type cmd /c dir C:\\Users", "!type python -c print(1+2)",
    "!type ipconfig /all", "!wait 2s", "!move 100 200", "!type PasswordIsHunter2!", "Wow2024GreatStream",
    "!type ThisIsAVeryLongCamelCaseIdentifierName", "!type getElementById('main').innerHTML", "@ReallyIron hi",
    "!type " + hashlib.sha256(b"x").hexdigest(), "!type " + hashlib.md5(b"y").hexdigest(),
    "!type C:\\Windows\\System32\\drivers\\etc\\hosts", "!type Set-ExecutionPolicy -Scope CurrentUser Bypass",
    "!type winget install Mozilla.Firefox", "!type ssh user@192.168.1.20 -p 2222",
]
enc = []
for s in SENT:
    b = s.encode()
    enc += [
        "!type " + base64.b64encode(b).decode(), base64.b64encode(b).decode(), base64.urlsafe_b64encode(b).decode(),
        "!type " + base64.b32encode(b).decode(), "!type " + b.hex(), "!type " + base64.b85encode(b).decode(),
        "!type " + base64.a85encode(b).decode(), "!type <~" + base64.a85encode(b).decode() + "~>",
        "!type " + "".join("\\x%02x" % c for c in b), "!type " + "".join("%%%02x" % c for c in b),
        "!type " + ",".join(str(c) for c in b), "!type " + " ".join(format(c, "08b") for c in b),
        "!type " + "".join("&#%d;" % c for c in b), "!type " + " ".join("%02x" % c for c in b),
        "!type " + base64.b64encode(s.encode("utf-16-le")).decode(),
        "!type " + " ".join(base64.b64encode(b).decode()[i:i + 6] for i in range(0, len(base64.b64encode(b)), 6)),
        "!type powershell -enc " + base64.b64encode(s.encode("utf-16-le")).decode(),
        "!type [System.Convert]::FromBase64String('" + base64.b64encode(b).decode() + "')",
        "!type echo " + base64.b64encode(b).decode() + " | base64 -d",
        "!type " + base64.b64encode(zlib.compress(b)).decode(),
        "!type " + "".join("\\u%04x" % c for c in b), "!type " + ",".join("0x%02x" % c for c in b),
    ]
fuzz = []
alpha = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/=_-!#$%&()*;<>?@^`{|}~ .,:"
for _ in range(1500):
    n = rnd.randint(8, 90)
    fuzz.append(("!type " if rnd.random() < 0.5 else "") + "".join(rnd.choice(alpha) for _ in range(n)))
for _ in range(300):
    fuzz.append("!type " + base64.b64encode(bytes(rnd.randrange(256) for _ in range(rnd.randint(8, 60)))).decode())
    fuzz.append(str(uuid.UUID(int=rnd.getrandbits(128))))
words = "the a of stream vm windows type open close fast slow chat viewer mod owner revert snapshot computer notepad".split()
for _ in range(500):
    fuzz.append(" ".join(rnd.choice(words) for _ in range(rnd.randint(3, 14))))

cases = []
for t in plain + enc + fuzz:
    for chat in (False, True):
        cases.append([t, chat, F._enc_scan(t, chat=chat)])
with open(sys.argv[2], "w", encoding="utf-8") as f:
    json.dump(cases, f, ensure_ascii=False)
print(len(cases), "cases,", sum(1 for c in cases if c[2]), "flagged")
