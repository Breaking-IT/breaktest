import groovy.json.JsonSlurper

// Example response: {"items":[{"label":"fixture-widget"},{"label":"fixture-gadget"}]}
def response = new JsonSlurper().parseText(prev.getResponseDataAsString())
response.items?.each { item ->
    if (item.label) {
        log.info('Fixture label: {}', item.label)
    }
}
