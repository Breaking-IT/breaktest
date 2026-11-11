import org.jsoup.Jsoup

def document = Jsoup.parse(prev.getResponseDataAsString())
def ticketNumbers = document.select('.purchased-ticket-number-list__item').collect { item ->
    def letters = item.select('.ticket-letters').text().replaceAll('\s+', '')
    def digits = item.select('.ticket-numbers').text().replaceAll('\s+', '')
    letters && digits ? letters + digits : null
}.findAll { it }

if (ticketNumbers.isEmpty()) {
    log.warn('No ticket number found in the order success response')
} else {
    ticketNumbers.each { ticketNumber ->
        log.info('Purchased ticket number: {}', ticketNumber)
    }
}