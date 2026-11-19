import org.jsoup.Jsoup

// Example response: <ul><li class="fixture-item">Fixture widget</li></ul>
def document = Jsoup.parse(prev.getResponseDataAsString())
document.select('.fixture-item').each { item ->
    log.info('Fixture label: {}', item.text())
}
