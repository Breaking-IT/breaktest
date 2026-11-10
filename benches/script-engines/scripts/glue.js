// Typical glue: parse a JSON response, pick values, build a string, set a variable.
const data = JSON.parse(response.body);
const items = data.items;
const item = items[Math.floor(Math.random() * items.length)];
let total = 0;
for (let i = 0; i < items.length; i++) {
    if (items[i].stock > 0) {
        total += items[i].price;
    }
}
const orderRef = 'order-' + item.id + '-' + data.token.substring(0, 8) + '-' + total.toFixed(2);
vars.put("orderRef", orderRef);
