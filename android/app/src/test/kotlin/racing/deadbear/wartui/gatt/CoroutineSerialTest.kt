package racing.deadbear.wartui.gatt

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.verify
import racing.deadbear.wartui.appcore.AppLog
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class CoroutineSerialTest {
    @Mock private lateinit var log: AppLog

    @Test
    fun `coroutine serial runs one task at a time when posted from many threads`() =
        runTest {
            // A real pool, so tasks that were not kept apart could overlap.
            val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
            val serial = CoroutineSerial(scope, Dispatchers.Default, log)
            val running = AtomicInteger()
            val overlaps = AtomicInteger()
            val ran = ConcurrentLinkedQueue<Pair<Int, Int>>()
            val left = AtomicInteger(THREADS * TASKS)
            val all = CompletableDeferred<Unit>()
            val go = CountDownLatch(1)

            val posters =
                (0 until THREADS).map { poster ->
                    thread {
                        go.await()
                        repeat(TASKS) { task ->
                            serial.run {
                                if (running.incrementAndGet() != 1) overlaps.incrementAndGet()
                                ran.add(poster to task)
                                Thread.yield()
                                running.decrementAndGet()
                                if (left.decrementAndGet() == 0) all.complete(Unit)
                            }
                        }
                    }
                }
            go.countDown()
            posters.forEach { it.join() }
            all.await()
            scope.cancel()

            assertEquals(0, overlaps.get())
            val order = ran.groupBy({ it.first }, { it.second })
            (0 until THREADS).forEach { assertEquals((0 until TASKS).toList(), order[it]) }
        }

    @Test
    fun `coroutine serial runs later task after its delay`() =
        runTest {
            val serial = CoroutineSerial(backgroundScope, StandardTestDispatcher(testScheduler), log)
            val ran = ArrayList<String>()

            serial.later(500) { ran.add("later") }
            serial.run { ran.add("now") }
            advanceTimeBy(499)
            runCurrent()

            assertEquals(listOf("now"), ran)

            advanceTimeBy(1)
            runCurrent()

            assertEquals(listOf("now", "later"), ran)
        }

    @Test
    fun `coroutine serial runs next task when one throws`() =
        runTest {
            val serial = CoroutineSerial(backgroundScope, StandardTestDispatcher(testScheduler), log)
            var ran = false

            serial.run { error("a bug in a task") }
            serial.run { ran = true }
            runCurrent()

            assertTrue(ran)
            // The throw is a bug, so it is reported for the bench to find.
            verify(log).warn(any())
        }

    @Test
    fun `coroutine serial runs next task when one throws cancellation`() =
        runTest {
            val serial = CoroutineSerial(backgroundScope, StandardTestDispatcher(testScheduler), log)
            var ran = false

            serial.run { throw CancellationException("not the drain's") }
            serial.run { ran = true }
            runCurrent()

            assertTrue(ran)
            verify(log).warn(any())
        }

    private companion object {
        const val THREADS = 8
        const val TASKS = 500
    }
}
