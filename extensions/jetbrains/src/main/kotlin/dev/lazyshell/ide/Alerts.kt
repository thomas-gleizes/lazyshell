package dev.lazyshell.ide

/** Something worth interrupting the user for: a session that went wrong. */
data class Alert(val session: Session, val title: String, val message: String, val fatal: Boolean)

object Alerts {
    /**
     * The sessions that went wrong between two polls, judged on the change of state (not on the
     * state itself), so a session that stays failed is reported once. A session being stopped on
     * purpose is not an alert, and neither is a task that ends with code 0.
     */
    fun between(previous: List<Session>, next: List<Session>): List<Alert> {
        val before = previous.associateBy { it.name }
        return next.mapNotNull { session ->
            val old = before[session.name] ?: return@mapNotNull null
            if (old.stateKind == session.stateKind && old.gaveUp == session.gaveUp) return@mapNotNull null
            val name = session.displayName
            when {
                session.gaveUp != null && old.gaveUp == null ->
                    Alert(session, "$name gave up", "Still failing after ${session.gaveUp} automatic restarts.", true)
                session.stateKind == "exited" && old.stateKind != "stopping" && session.exitCode != 0 ->
                    Alert(session, "$name exited with code ${session.exitCode ?: "?"}", "Open the output to see why.", true)
                session.stateKind == "not_ready" ->
                    Alert(session, "$name is not ready", "Its readiness probe timed out; the process is still running.", false)
                session.stateKind == "blocked" && old.stateKind != "blocked" ->
                    Alert(session, "$name is blocked", session.wait ?: "A dependency failed.", false)
                else -> null
            }
        }
    }
}
