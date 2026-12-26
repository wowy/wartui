package racing.deadbear.wartui.source

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.provider.Settings
import android.telephony.CellIdentity
import android.telephony.CellIdentityNr
import android.telephony.CellInfo
import android.telephony.CellInfoGsm
import android.telephony.CellInfoLte
import android.telephony.CellInfoNr
import android.telephony.CellInfoWcdma
import android.telephony.TelephonyManager
import android.util.Log
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import racing.deadbear.wartui.core.CellTech
import racing.deadbear.wartui.platform.broadcasts
import racing.deadbear.wartui.platform.location.locationServices
import java.util.concurrent.atomic.AtomicReference

/**
 * [CellScanner] on the platform's `TelephonyManager`.
 *
 * Android asks for precise location alone for this call. Its answer comes on the main thread, which
 * only hands it over: the cells are read on the caller's.
 *
 * No cell's identity, no operator's name and no exception's message reaches the log. The pump asks
 * every 2 s, so a failure that repeats is logged once, until a request is answered.
 */
class AndroidCellScanner(
    private val context: Context,
) : CellScanner {
    private val telephony: TelephonyManager? = context.getSystemService(TelephonyManager::class.java)

    /** The failure last logged, or null once a request has been answered. */
    private val logged = AtomicReference<String?>()

    /** Whether the phone has cellular radio access at all. Without it, no request can be made. */
    val hasCellular: Boolean =
        telephony != null && context.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY_RADIO_ACCESS)

    override suspend fun request(): CellAnswer {
        if (telephony == null || !hasCellular) return CellAnswer.Failed(CellFailure.Unavailable)
        // Completed at most once whatever Android calls, and an answer after a cancel goes nowhere.
        val answer = CompletableDeferred<Reply>()
        val callback =
            object : TelephonyManager.CellInfoCallback() {
                override fun onCellInfo(cells: List<CellInfo>) {
                    answer.complete(Reply.Cells(cells))
                }

                override fun onError(
                    errorCode: Int,
                    detail: Throwable?,
                ) {
                    answer.complete(Reply.Error(errorCode, detail))
                }
            }
        try {
            telephony.requestCellInfoUpdate(context.mainExecutor, callback)
        } catch (e: SecurityException) {
            return failed(CellFailure.Refused, "${e::class.simpleName}")
        } catch (e: IllegalStateException) {
            return failed(CellFailure.Unavailable, "${e::class.simpleName}")
        } catch (e: UnsupportedOperationException) {
            return failed(CellFailure.Unavailable, "${e::class.simpleName}")
        }
        return when (val reply = answer.await()) {
            is Reply.Cells -> {
                logged.set(null)
                CellAnswer.Heard(reply.cells.mapNotNull(::platformCell))
            }

            is Reply.Error -> {
                val why = if (reply.code == TelephonyManager.CellInfoCallback.ERROR_TIMEOUT) CellFailure.Timeout else CellFailure.Modem
                failed(why, "Android's cell error ${reply.code}, ${reply.detail?.let { it::class.simpleName } ?: "no exception"}")
            }
        }
    }

    private fun failed(
        why: CellFailure,
        what: String,
    ): CellAnswer {
        if (logged.getAndSet(what) != what) Log.w(TAG, "a request for cell towers failed ($what)")
        return CellAnswer.Failed(why)
    }

    override fun airplaneMode(): Flow<Boolean> =
        context
            .broadcasts(IntentFilter(Intent.ACTION_AIRPLANE_MODE_CHANGED), first = ::isAirplaneMode) { isAirplaneMode() }
            .distinctUntilChanged()

    private fun isAirplaneMode(): Boolean = Settings.Global.getInt(context.contentResolver, Settings.Global.AIRPLANE_MODE_ON, 0) != 0

    override fun locationEnabled(): Flow<Boolean> = context.locationServices()

    /** Every technology the app reads: Android tells which of them a phone has to system apps alone. */
    override fun technologies(): String = if (hasCellular) "GSM, WCDMA, LTE, NR" else ""

    /** What Android's callback gave, before it is read. */
    private sealed interface Reply {
        class Cells(
            val cells: List<CellInfo>,
        ) : Reply

        class Error(
            val code: Int,
            val detail: Throwable?,
        ) : Reply
    }

    private companion object {
        const val TAG = "wartui"

        /** [info] in this package's terms, or null for a technology no capture keeps, such as CDMA. */
        fun platformCell(info: CellInfo): PlatformCell? =
            when (info) {
                is CellInfoGsm -> {
                    val id = info.cellIdentity
                    cell(info, id, CellTech.GSM, id.mccString, id.mncString, id.lac, id.cid.toLong(), id.arfcn)
                }

                is CellInfoWcdma -> {
                    val id = info.cellIdentity
                    cell(info, id, CellTech.WCDMA, id.mccString, id.mncString, id.lac, id.cid.toLong(), id.uarfcn)
                }

                is CellInfoLte -> {
                    val id = info.cellIdentity
                    cell(info, id, CellTech.LTE, id.mccString, id.mncString, id.tac, id.ci.toLong(), id.earfcn)
                }

                is CellInfoNr -> {
                    // Android types this one as its parent.
                    (info.cellIdentity as? CellIdentityNr)?.let { id ->
                        cell(info, id, CellTech.NR, id.mccString, id.mncString, id.tac, id.nci, id.nrarfcn)
                    }
                }

                else -> {
                    null
                }
            }

        fun cell(
            info: CellInfo,
            id: CellIdentity,
            tech: CellTech,
            mcc: String?,
            mnc: String?,
            area: Int,
            cellId: Long,
            channel: Int,
        ): PlatformCell =
            platformCell(
                tech = tech,
                registered = info.isRegistered,
                mcc = mcc,
                mnc = mnc,
                area = area,
                cellId = cellId,
                channel = channel,
                operator = id.operatorAlphaLong,
                dbm = info.cellSignalStrength.dbm,
                timestampMs = info.timestampMillis,
            )
    }
}
