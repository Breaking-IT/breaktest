// Port of the reference JSR223 preprocessor: 16-digit, Visa-like Luhn number.
let partial = "4";
for (let i = 0; i < 14; i++) partial += Math.floor(Math.random() * 10);
let sum = 0;
let doubleDigit = true;
for (let i = partial.length - 1; i >= 0; i--) {
  let digit = Number(partial[i]);
  if (doubleDigit) { digit *= 2; if (digit > 9) digit -= 9; }
  sum += digit;
  doubleDigit = !doubleDigit;
}
const number = partial + ((10 - sum % 10) % 10);
const month = 1 + Math.floor(Math.random() * 12);
const year = (new Date().getFullYear() + 1 + Math.floor(Math.random() * 4)) % 100;
vars.put("creditCardNumber", number);
vars.put("creditCardExpiry", String(month).padStart(2, "0") + "/" + String(year).padStart(2, "0"));
vars.put("creditCardCvv", String(Math.floor(Math.random() * 1000)).padStart(3, "0"));
// Before hooks receive the prepared request. Explicitly update its body too.
// The reference generates expiry/CVV but sends the recorded 12/30 and 123.
const body = JSON.parse(request.body);
body.cardNumber = number;
request.body = JSON.stringify(body);
