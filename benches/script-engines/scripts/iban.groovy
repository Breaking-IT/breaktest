// Generates an account-shaped fixture with a fictional prefix and issuer.
def issuers = ["FAKA", "FAKB", "FAKC", "FAKD", "FAKE", "FAKF", "FAKG", "FAKH", "FAKI"]
def random = java.util.concurrent.ThreadLocalRandom.current()
def issuer = issuers[random.nextInt(issuers.size())]
String account
while (true) {
    def digits = new StringBuilder('0')
    int weightedSum = 0
    for (int weight = 9; weight >= 2; weight--) {
        int digit = random.nextInt(weight == 9 ? 1 : 0, 10)
        digits.append(digit)
        weightedSum += digit * weight
    }
    int check = (11 - weightedSum % 11) % 11
    if (check < 10) {
        account = digits.append(check).toString()
        break
    }
}

def prefix = new StringBuilder()
for (int i = 0; i < issuer.length(); i++) {
    prefix.append((int) issuer.charAt(i) - 55)
}
def digits = new BigInteger(prefix.toString() + account + '353500')
def check = (98 - digits.mod(BigInteger.valueOf(97)).intValue()).toString().padLeft(2, '0')
def fixture = ["ZZ${check}", issuer, account.substring(0, 4), account.substring(4)].join('　')
log.info('iban = ' + fixture)
vars.put('iban', fixture)
