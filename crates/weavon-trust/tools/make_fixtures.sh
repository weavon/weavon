#!/bin/sh
# Makes the certificates and the CMS signatures of `tests/data` with OpenSSL
# 3.4 or later, so the tests check this crate against a different program.
set -eu
data=$(CDPATH='' cd -- "$(dirname -- "$0")/../tests/data" && pwd)
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
cd "$work"

printf 'The signed bytes of a PDF file.' >message
from=20250101000000Z
to=20450101000000Z

key() {
	name=$1
	shift
	openssl genpkey -out "$name.key" "$@" 2>/dev/null
}

fixed_key() {
	{
		printf '\060\056\002\001\000\060\005\006\003\053\145\160\004\042\004\040'
		head -c 32 /dev/zero | tr '\000' "\\00$2"
	} | openssl pkey -inform DER -out "$1.key"
}

certificate() {
	name=$1 issuer=$2
	printf '%b' "$3" >extensions
	shift 3
	openssl req -new -key "$name.key" -subj "/O=Weavon tests/CN=$name" -out request
	if [ "$issuer" = "$name" ]; then
		set -- -signkey "$name.key" "$@"
	else
		set -- -CA "$issuer.pem" -CAkey "$issuer.key" "$@"
	fi
	openssl x509 -req -in request -extfile extensions \
		-not_before "$from" -not_after "$to" -out "$name.pem" "$@" 2>/dev/null
	openssl x509 -in "$name.pem" -outform DER -out "$data/$name.der"
}

signature() {
	name=$1 signer=$2
	shift 2
	openssl cms -sign -binary -in message -signer "$signer.pem" -inkey "$signer.key" \
		-certfile issuing.pem -outform DER -out "$data/$name.p7s" "$@"
}

compressed_key() {
	name=$1 curve=$2 prefix=$3
	while :; do
		openssl ecparam -name "$curve" -genkey -noout -out "$name.key" 2>/dev/null
		openssl ec -in "$name.key" -pubout -conv_form compressed -out "$name.pub" 2>/dev/null
		got=$(openssl pkey -pubin -in "$name.pub" -text -noout 2>/dev/null \
			| awk '/pub:/{getline; gsub(/[^0-9a-f]/,""); print substr($0,1,2); exit}')
		[ "$got" = "$prefix" ] && break
	done
}

compressed_signature() {
	name=$1 signer=$2
	shift 2
	openssl cms -sign -binary -in message -signer "$signer.pem" -inkey "$signer.key" \
		-outform DER -out "$data/$name.p7s" "$@"
}

compressed_pdf() {
	name=$1 signer=$2 md=$3
	openssl cms -sign -binary -in pdf-bytes -signer "$signer.pem" -inkey "$signer.key" \
		-md "$md" -cades -outform DER -out "$name.cms"
	hex=$(od -An -tx1 -v "$name.cms" | tr -d ' \n\r\t' | tr 'a-f' 'A-F')
	pad=$((6000 - ${#hex}))
	[ "$pad" -ge 0 ]
	{
		cat pdf-prefix
		printf '<%s' "$hex"
		head -c "$pad" /dev/zero | tr '\000' '0'
		printf '>'
		cat pdf-suffix
	} >"$data/$name.pdf"
}

can_issue='basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign\nsubjectKeyIdentifier=hash\n'
can_sign='basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nsubjectKeyIdentifier=hash\n'

key root -algorithm EC -pkeyopt ec_paramgen_curve:P-384
certificate root root "$can_issue" -sha384
key issuing -algorithm RSA -pkeyopt rsa_keygen_bits:2048
certificate issuing root "$can_issue" -sha384
key rsa -algorithm RSA -pkeyopt rsa_keygen_bits:2048
certificate rsa issuing "$can_sign" -sha256
# With 2049 bits, the PSS block is one byte shorter than the modulus.
key rsa2049 -algorithm RSA -pkeyopt rsa_keygen_bits:2049
certificate rsa2049 issuing "$can_sign" -sha512 -sigopt rsa_padding_mode:pss
key p256 -algorithm EC -pkeyopt ec_paramgen_curve:P-256
certificate p256 issuing "$can_sign" -sha384
key p384 -algorithm EC -pkeyopt ec_paramgen_curve:P-384
certificate p384 issuing "$can_sign" -sha256
key p521 -algorithm EC -pkeyopt ec_paramgen_curve:P-521
certificate p521 issuing "$can_sign" -sha256
compressed_key root-compressed secp384r1 02
certificate root-compressed root-compressed "$can_issue" -force_pubkey root-compressed.pub -sha384
compressed_key p256-compressed prime256v1 02
certificate p256-compressed root-compressed "$can_sign" -force_pubkey p256-compressed.pub -sha384
compressed_key p384-compressed secp384r1 03
certificate p384-compressed root-compressed "$can_sign" -force_pubkey p384-compressed.pub -sha384
compressed_key p521-compressed secp521r1 03
certificate p521-compressed root-compressed "$can_sign" -force_pubkey p521-compressed.pub -sha384
key rsa1024 -algorithm RSA -pkeyopt rsa_keygen_bits:1024
certificate rsa1024 issuing "$can_sign" -sha256
fixed_key signer 7
certificate signer issuing "$can_sign" -sha256
fixed_key stamper 6
certificate stamper issuing "${can_sign}extendedKeyUsage=critical,timeStamping\n" -sha256
key tsa -algorithm EC -pkeyopt ec_paramgen_curve:P-384
certificate tsa issuing "${can_sign}extendedKeyUsage=critical,timeStamping\n" -sha256

key below-leaf -algorithm ED25519
certificate below-leaf p256 "$can_sign" -sha256
key critical -algorithm ED25519
certificate critical issuing "${can_sign}1.2.3.4=critical,ASN1:NULL\n" -sha256
key short-path -algorithm ED25519
certificate short-path root "basicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign\n" -sha384
key sub-issuer -algorithm ED25519
certificate sub-issuer short-path "$can_issue"
key too-deep -algorithm ED25519
certificate too-deep sub-issuer "$can_sign"
from=20200101000000Z to=20210101000000Z
key expired -algorithm ED25519
certificate expired issuing "$can_sign" -sha256

signature rsa-pkcs1 rsa -md sha256
signature rsa-pkcs1-sha512 rsa -md sha512 -cades
signature rsa-pss rsa -md sha256 -keyopt rsa_padding_mode:pss
signature rsa2049-pss rsa2049 -md sha384 -keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:20
signature rsa2049-pkcs1 rsa2049 -md sha384
signature p256 p256 -md sha256
signature p384 p384 -md sha384 -cades -keyid
signature p521 p521 -md sha512
compressed_signature p256-compressed p256-compressed -md sha256 -cades
compressed_signature p384-compressed p384-compressed -md sha384 -cades
compressed_signature p521-compressed p521-compressed -md sha512 -cades
printf '%%PDF-1.7\n%%\342\343\317\323\n1 0 obj\n<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R]/SigFlags 3>>>>\nendobj\n2 0 obj\n<</Type/Pages/Kids[3 0 R]/Count 1/MediaBox[0 0 612 792]>>\nendobj\n3 0 obj\n<</Type/Page/Parent 2 0 R/Contents 4 0 R/Annots[5 0 R]>>\nendobj\n4 0 obj\n<</Length 0>>\nstream\n\nendstream\nendobj\n5 0 obj\n<</Type/Annot/Subtype/Widget/FT/Sig/T(first)/Rect[0 0 0 0]/P 3 0 R/V 6 0 R>>\nendobj\n6 0 obj\n<</Type/Sig/Filter/Adobe.PPKLite/SubFilter/ETSI.CAdES.detached/ByteRange [0 513 6515 232]                        /Contents ' >pdf-prefix
printf '/M(D:20260602000000Z)>>\nendobj\nxref\n0 7\n0000000000 65535 f \n0000000015 00000 n \n0000000098 00000 n \n0000000171 00000 n \n0000000243 00000 n \n0000000290 00000 n \n0000000382 00000 n \ntrailer\n<</Size 7/Root 1 0 R>>\nstartxref\n6546\n%%%%EOF\n' >pdf-suffix
[ "$(wc -c <pdf-prefix)" -eq 513 ]
[ "$(wc -c <pdf-suffix)" -eq 232 ]
cat pdf-prefix pdf-suffix >pdf-bytes
compressed_pdf pdf-p256-compressed p256-compressed sha256
compressed_pdf pdf-p384-compressed p384-compressed sha384
signature p256-no-attributes p256 -md sha256 -noattr
signature ed25519 signer -md sha512
signature rsa1024 rsa1024 -md sha256
signature rsa-sha1 rsa -md sha1

cat >tsa.cnf <<'CNF'
[tsa]
default_tsa = authority
[authority]
serial = serial
signer_digest = sha384
default_policy = 1.2.3.4
digests = sha256, sha384, sha512
CNF
echo 01 >serial
openssl ts -query -data message -sha256 -cert -out query 2>/dev/null
openssl ts -reply -config tsa.cnf -queryfile query -signer tsa.pem -inkey tsa.key \
	-chain issuing.pem -token_out -out "$data/timestamp.p7s" 2>/dev/null
