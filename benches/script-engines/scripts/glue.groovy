// Typical glue: parse a JSON response, pick values, build a string, set a variable.
def data = new groovy.json.JsonSlurper().parseText(response.body)
def items = data.items
def item = items[java.util.concurrent.ThreadLocalRandom.current().nextInt(items.size())]
def total = 0.0d
for (it in items) {
    if (it.stock > 0) {
        total += it.price
    }
}
def orderRef = 'order-' + item.id + '-' + data.token.substring(0, 8) + '-' + String.format(Locale.ROOT, '%.2f', total)
vars.put("orderRef", orderRef)
