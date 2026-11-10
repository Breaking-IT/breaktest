def generateReknr() {
    while (true) {
        def n1 = 0
        def n2 = Math.abs(new Random().nextInt() % 9) + 1
        def n3 = Math.abs(new Random().nextInt() % 10)
        def n4 = Math.abs(new Random().nextInt() % 10)
        def n5 = Math.abs(new Random().nextInt() % 10)
        def n6 = Math.abs(new Random().nextInt() % 10)
        def n7 = Math.abs(new Random().nextInt() % 10)
        def n8 = Math.abs(new Random().nextInt() % 10)
        def n9 = Math.abs(new Random().nextInt() % 10)
        def n10 = 0;

        def reknrpart1 = (n1 * 10) + (n2 * 9) + (n3 * 8) + (n4 * 7) + (n5 * 6) + (n6 * 5) + (n7 * 4) + (n8 * 3) + (n9 * 2)

        def modulo = reknrpart1 % 11;
        if (modulo != 1) {
            if (modulo > 0) {
                n10 = 11 - modulo;
            }
            return '' + n1 + n2 + n3 + n4 + n5 + n6 + n7 + n8 + n9 + n10;
        }
    }
}

def bankCodes = [
    "NLOB",
    "INGB",
    "RABO",
    "ABNA",
    "ASNB",
    "BUNQ",
    "KNAB",
    "SNSB",
    "TRIO"
]
def bic = bankCodes[java.util.concurrent.ThreadLocalRandom.current().nextInt(bankCodes.size())]

StringBuilder controlenr_prefix = new StringBuilder();
char[] letters = bic.toCharArray();

for (char ch : letters) {
    letterInt = new Integer((byte) ch);
    controlenr_prefix.append(letterInt - 55);
}

def controlenr_postfix = "232100" //NL
def rekeningnr = generateReknr()
def controlenr = new BigInteger(controlenr_prefix + rekeningnr + controlenr_postfix);
def controlegetal = 98 - (controlenr % 97)
if (controlegetal < 10) {
    controlegetal = '0' + controlegetal
}
def iban = 'NL' + controlegetal + bic + rekeningnr

// Insert spaces for desired format
def formattedIban = iban.substring(0, 4) + '　' +
                    iban.substring(4, 8) + '　' +
                    iban.substring(8, 12) + '　' +
                    iban.substring(12)

log.info 'iban = ' + formattedIban

vars.put("iban", formattedIban)
