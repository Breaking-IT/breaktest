import groovy.json.JsonSlurper

try {
    def payload = new JsonSlurper().parseText(prev.getResponseDataAsString())
    payload.result?.each { participation ->
        participation.tickets?.each { ticketGroup ->
            ticketGroup.ticketList?.each { ticket ->
                if (ticket.numbers != null) {
                    String ticketNumber = (ticket.letters ?: '').toString() + ticket.numbers.toString()
                    log.info('Ticket number: {}', ticketNumber)
                }
            }
        }
    }
} catch (Exception e) {
    log.warn('Could not read ticket numbers from /api/participations response: {}', e.getMessage())
}
