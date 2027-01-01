package studio.pureblack.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.*
import org.json.JSONObject
import studio.pureblack.*
import studio.pureblack.engine.*
import java.util.Locale
import kotlin.math.*

private fun modeName(mode: EngineMode) = when (mode) {
    EngineMode.LegacyMedia3 -> localized("Standard · Media3","Стандартный · Media3")
    EngineMode.Auto -> localized("Automatic · USB / Oboe","Автоматический · USB / Oboe")
    EngineMode.Oboe -> localized("System audio · Oboe","Системный звук · Oboe")
    EngineMode.UsbDirect -> "USB Direct"
}
internal fun engineReason(key: String): String = when (key) {
    "Active" -> localized("Active","Активен")
    "NotRequested" -> localized("Not requested","Не запрошен")
    "HardwareVolumeUnverified" -> localized("DAC volume not safely verified","Безопасная аппаратная громкость ЦАП не подтверждена")
    "SafetyGainRequired" -> localized("Safe volume required; reduce DAC level","Требуется безопасный уровень громкости ЦАП")
    "NoSource" -> localized("No track loaded","Нет источника")
    "SampleRateMismatch" -> localized("Sample rates differ","Частоты не совпадают")
    "FormatConverted" -> localized("Sample format converted","Преобразован формат")
    "DspEnabled" -> localized("DSP changes samples","Включена обработка DSP")
    "ResamplerActive" -> localized("Resampling active","Активен ресемплер")
    "UsbPermissionMissing" -> localized("No USB permission. Connect the DAC and allow USB access.","Нет разрешения USB. Подключи ЦАП и разреши доступ к USB.")
    "UsbDescriptorUnsupported" -> localized("USB format unsupported","Формат USB не поддерживается")
    "FirmwareFallback" -> localized("System fallback","Резервный вывод")
    "UnverifiedRoute" -> localized("Route not verifiable","Тракт не подтверждён")
    "SoftwareVolume" -> localized("Off: software volume changes the samples","Не активен: программная громкость меняет отсчёты")
    "StreamTransition" -> localized("Track transition","Смена трека")
    "EngineUnavailable" -> localized("Native library unavailable. Using Media3.","Нативная библиотека недоступна. Используется Media3.")
    "UsbDeviceMissing" -> localized("No USB audio DAC connected","USB-ЦАП не подключён")
    "AudioFocusDenied" -> localized("Audio focus denied","Нет аудиофокуса")
    "UsbOpenFailed" -> localized("Could not open DAC","Не удалось открыть ЦАП")
    "UsbPermissionPending" -> localized("Waiting for Android USB permission","Ожидаем разрешение Android на USB")
    "DeviceDisconnected", "USB disconnected", "USB device detached", "USB: Disconnected" ->
        localized("Audio device disconnected","Аудиоустройство отключено")
    "USB transport stopped" -> localized("USB audio transfer stopped","Передача звука по USB остановлена")
    "USB disconnected; using Android output" -> localized("USB disconnected; using Android output","USB отключён; используется вывод Android")
    "Audio route disconnected repeatedly" -> localized("Audio route disconnected repeatedly","Аудиоустройство неоднократно отключалось")
    "Engine error" -> localized("Audio engine error","Ошибка аудиодвижка")
    "Native engine unavailable" -> localized("Native engine unavailable","Нативный аудиодвижок недоступен")
    "UnsupportedFormat" -> localized("Unsupported audio format","Формат звука не поддерживается")
    "SinkUnavailable" -> localized("Audio output unavailable","Вывод звука недоступен")
    "USB actual format differs from negotiation" -> localized("DAC format differs from negotiation","Формат ЦАП не совпадает с согласованным")
    "Noncanonical USB PCM format" -> localized("Unsupported USB PCM packing","Неподдерживаемая упаковка PCM по USB")
    "Oboe could not open this device" -> localized("Oboe could not open this device","Oboe не смог открыть это устройство")
    else -> when {
        key.contains("using software gain",ignoreCase=true) -> localized("Hardware volume unavailable; SONIQ is adjusting the samples instead.",
            "Аппаратная громкость недоступна. Уровень меняет SONIQ.")
        key.contains("No permitted USB DAC", ignoreCase=true) -> engineReason("UsbPermissionMissing")
        key.startsWith("USB: ShortPacket") -> localized("Short USB packet", "Короткий пакет USB") + " · " + key
        key.startsWith("USB: Packet") -> localized("USB packet error", "Ошибка USB-пакета") + " · " + key
        key.startsWith("USB: Transfer") || key.startsWith("USB: Transport") ->
            localized("USB transfer error", "Ошибка передачи USB") + " · " + key
        key == "USB: InvalidFeedback" -> localized("Invalid DAC clock feedback", "Некорректная обратная связь частоты ЦАП")
        key.startsWith("UsbPermissionMissing:") -> engineReason("UsbPermissionMissing")
        key.startsWith("UsbDescriptorUnsupported:") -> engineReason("UsbDescriptorUnsupported") + " · " + key.substringAfter(": ")
        key.startsWith("SinkUnavailable:") -> engineReason("SinkUnavailable") + " · " + key.substringAfter(": ")
        key.startsWith("DeviceDisconnected:") -> engineReason("DeviceDisconnected") + " · " + key.substringAfter(": ")
        key.startsWith("UnsupportedFormat:") -> engineReason("UnsupportedFormat") + " · " + key.substringAfter(": ")
        else -> key
    }
}
internal fun stateLabel(key:String) = when(key) {
    "Idle" -> localized("Idle","Остановлен")
    "Loading" -> localized("Loading","Загрузка")
    "Playing" -> localized("Playing","Воспроизведение")
    "Paused" -> localized("Paused","Пауза")
    "Buffering" -> localized("Buffering","Буферизация")
    "Error" -> localized("Error","Ошибка")
    else -> key
}
private fun JSONObject?.field(k: String) = this?.takeUnless { it.isNull(k) }?.opt(k)?.toString() ?: "—"

internal fun nativeStreamLabel(j: JSONObject?): String = nativePcmLabel(j?.optJSONObject("output_format")) ?: when (j.field("state")) {
    "Idle", "Paused", "Error" -> localized("No stream open", "Поток не открыт")
    "Loading", "Buffering" -> localized("Negotiating stream format", "Согласование формата потока")
    else -> localized("Format not reported", "Формат потока не указан")
}

internal fun nativeBitPerfectLabel(j: JSONObject?): String {
    val bit = j?.optJSONObject("bit_perfect_status") ?: return localized("Not verified", "Не подтверждён")
    if (bit.optString("status") == "Active" && nativePcmLabel(j?.optJSONObject("output_format")) == null)
        return localized("Not verified", "Не подтверждён")
    if (j.field("state") != "Playing" && (bit.optString("status") == "Active" || bit.optString("reason") == "StreamTransition"))
        return localized("Not currently verified", "Сейчас не подтверждён") + " · " + stateLabel(j.field("state"))
    return if (bit.optString("status") == "Active") engineReason("Active") else engineReason(bit.field("reason"))
}

internal fun engineNotices(report: EngineReport): List<String> {
    val j = report.snapshot
    val err = j?.optJSONObject("last_error")
    // Keep diagnostic details while localising the common code/permission/transport reasons.
    val error = err?.let { e ->
        val code = e.field("code")
        val message = e.field("message")
        if (code != "—") "$code: $message" else message
    }
    return listOfNotNull(report.issue, j.field("warning"), error)
        .filter { it.isNotBlank() && it != "—" }.map(::engineReason).distinct()
}

private fun usbPausedMessage() = localized("USB output stopped. Reconnect the DAC or choose another output, then resume playback.",
    "Вывод USB остановлен. Подключи ЦАП или выбери другой вывод, затем продолжи воспроизведение.")

@Composable fun EngineScreen(m: StudioModel, back: () -> Unit) {
    val opts by m.studio.engine.options.collectAsStateWithLifecycle()
    val report by m.studio.engine.report.collectAsStateWithLifecycle()
    var tab by rememberSaveable { mutableIntStateOf(0) }
    val scrollState = key(tab) { rememberScrollState() }
    Column(Modifier.fillMaxSize().verticalScroll(scrollState).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Glyph(Icons.AutoMirrored.Rounded.ArrowBack, localized("Back","Назад"), click = back)
            Heading(localized("Audio engine","Аудиодвижок"))
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf(localized("Output","Вывод"),localized("Signal path","Тракт"),"DSP").forEachIndexed { i,t ->
                FilterChip(selected = i == tab, onClick = { tab = i }, label = { Text(t) })
            }
        }
        when (tab) {
            0 -> {
                EnginePanel(localized("Playback engine","Движок воспроизведения")) {
                    EngineMode.entries.forEach { mode ->
                        val enabled = mode == EngineMode.LegacyMedia3 || NativeBindings.available
                        Row(Modifier.fillMaxWidth().clickable(enabled) {
                            m.selectEngineMode(mode)
                        },
                            verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(selected = opts.mode == mode,enabled = enabled,onClick = null, modifier = Modifier.padding(12.dp))
                            Text(modeName(mode),color = if (enabled) Paper else Muted,modifier = Modifier.padding(vertical = 10.dp))
                        }
                    }
                    Label(if (!NativeBindings.available) engineReason("EngineUnavailable") else
                        when (opts.mode) {
                            EngineMode.LegacyMedia3 -> localized("Standard Android playback.", "Стандартный вывод Android.")
                            EngineMode.Oboe -> localized("Uses the Android mixer. Recommended for Bluetooth.", "Через микшер Android. Подходит для Bluetooth.")
                            EngineMode.Auto -> localized("Uses a permitted DAC when available; otherwise uses Oboe.", "Если доступен ЦАП с разрешением, используется USB. Иначе используется Oboe.")
                            EngineMode.UsbDirect -> localized("Bypasses the Android mixer. Connect your DAC, then allow USB access.", "В обход микшера Android. Подключи ЦАП и разреши доступ к USB.")
                        },lines = 5)
                    if (opts.mode in listOf(EngineMode.Auto, EngineMode.UsbDirect)) {
                        if (report.snapshot?.optBoolean("usb_paused") == true) Label(usbPausedMessage(), lines=4)
                        engineNotices(report).forEach { Label(it, lines=4) }
                    }
                    NativeBindings.loadError?.let { error ->
                        Label(localized("Engine load error (not a USB connection issue):",
                            "Ошибка загрузки движка (не связана с подключением USB):") + " " + error, lines = 6)
                    }
                    if (opts.mode in listOf(EngineMode.Auto,EngineMode.UsbDirect)) WideButton(localized("Connect USB DAC","Подключить USB-ЦАП"),
                        Icons.Rounded.Usb, click = m::requestEngineUsb)
                }
                if (opts.mode != EngineMode.LegacyMedia3 && NativeBindings.available) {
                    BitPerfectPanel(m,opts,report)
                    key(opts.profileName, opts.usbProfile, opts.mode, opts.volumeMode, opts.bitPerfectRequested) { VolumePanel(m, opts, report) }
                    EnginePanel(localized("Sample rate conversion","Преобразование частоты")) {
                        val labels = listOf(localized("Balanced","Баланс"), localized("High","Высокое"))
                        OptionMenu(localized("Quality","Качество"), labels[if (opts.quality=="High") 1 else 0], labels, enabled=!opts.bitPerfectRequested) { i ->
                            m.studio.engine.change { it.copy(quality=if (i==1) "High" else "Balanced") }
                        }
                        Label(localized("Used only when the file and output sample rates differ.",
                            "Работает только тогда, когда частота файла отличается от частоты вывода."),lines=3)
                    }
                }
            }
            1 -> PathPanel(m)
            2 -> if (opts.mode == EngineMode.LegacyMedia3 || !NativeBindings.available)
                EnginePanel("DSP") { Label(localized("Select a native engine on the Output tab to enable processing.",
                    "Выбери нативный движок на вкладке «Вывод», чтобы включить обработку."),lines = 4) }
            else if(opts.bitPerfectRequested) EnginePanel("DSP") {
                Label(localized("Bit-perfect is requested. DSP and presets are bypassed. Turn it off on the Output tab to restore and edit them.",
                    "Запрошен Bit-perfect. DSP и пресеты отключены. Выключи режим на вкладке «Вывод», чтобы вернуть и настроить их."),lines=5)
            } else DspPanel(m,opts,report)
        }
        Spacer(Modifier.height(20.dp))
    }
}

private fun dacVolumeCapability(value: String) = when(value) {
    "Master" -> localized("Master channel", "Общий канал")
    "Channels" -> localized("Individual channels", "Отдельные каналы")
    "Unavailable" -> localized("Unavailable", "Недоступна")
    else -> localized("Not reported", "Не определена")
}

@Composable private fun BitPerfectPanel(m: StudioModel, opts: EngineOptions, report: EngineReport) {
    val j = report.snapshot
    val capability = j.field("usb_volume_capability")
    val canEnable = opts.usbProfile && j.field("active_sink")=="UsbUac" && j.field("state")=="Playing" &&
        capability in listOf("Master","Channels")
    var confirm by remember(opts.profileName, opts.mode, opts.bitPerfectRequested) { mutableStateOf(false) }
    EnginePanel("Bit-perfect") {
        ToggleRow(localized("Request unchanged PCM", "Запросить исходный PCM"),opts.bitPerfectRequested,
            enabled=opts.bitPerfectRequested || canEnable) { enabled ->
            if(enabled) confirm=true else m.studio.engine.setBitPerfectRequested(false)
        }
        val status = when {
            !opts.bitPerfectRequested && j?.optBoolean("bit_perfect_requested")==true ->
                localized("Turning off · ", "Выключение · ") + nativeBitPerfectLabel(j)
            !opts.bitPerfectRequested -> localized("Off", "Выключен")
            j?.optBoolean("bit_perfect_requested") != true -> localized("Requested · checking output", "Запрошен · проверка вывода")
            else -> nativeBitPerfectLabel(j)
        }
        Info(localized("Actual status", "Фактическое состояние"),status)
        if (j.field("active_sink")=="UsbUac" || opts.bitPerfectRequested) {
            Info(localized("DAC volume control", "Громкость ЦАП"),dacVolumeCapability(capability))
            Info(localized("Hardware gain verified", "Аппаратный уровень подтверждён"),
                if(j?.optBoolean("usb_hardware_verified")==true) localized("Yes", "Да") else localized("No", "Нет"))
            if (opts.bitPerfectRequested) j?.takeUnless { it.isNull("usb_hardware_note") }?.optString("usb_hardware_note")
                ?.takeIf{it.isNotBlank()}?.let { Label(engineReason(it),lines=4,size=12) }
        }
        if (opts.bitPerfectRequested) Label(localized("Only active when PCM is unchanged and hardware gain is verified; software volume otherwise blocks bit-perfect. Normal DSP returns when switched off. Reconnect requires a fresh request.",
            "Режим активен лишь при неизменном PCM и подтверждённой аппаратной громкости; программная громкость блокирует Bit-perfect. После выключения DSP вернётся. При новом подключении нужен новый запрос."),lines=7,size=12)
        else if (!canEnable) Label(when {
            capability=="Unavailable" -> localized("The DAC does not expose suitable hardware volume. Keep software volume for safe listening.","У ЦАП нет подходящей аппаратной громкости. Используй программную для безопасного прослушивания.")
            j.field("active_sink")=="UsbUac" && j.field("state")=="Playing" -> localized("Hardware volume capability was not reported. Keep software volume; if your DAC supports hardware gain, select DAC hardware to test it.","Возможности аппаратной громкости не определены. Оставь программную или, если ЦАП поддерживает регулировку, выбери аппаратную для проверки.")
            else -> localized("Start a track on USB Direct to check hardware volume capability.","Запусти трек через USB Direct, чтобы проверить аппаратную громкость.")
        },lines=5,size=12)
        else Label(localized("Requires matching PCM format and confirmed hardware attenuation; effects will be bypassed.",
            "Нужны совпадающие параметры PCM и подтверждённая аппаратная громкость; эффекты будут отключены."),lines=4,size=12)
        if(confirm) AlertDialog(onDismissRequest={confirm=false},containerColor=Panel,
            title={Text(localized("Request Bit-perfect?", "Запросить Bit-perfect?"))},
            text={Text(localized("SONIQ will temporarily bypass DSP and cap the requested level at ${gainLabel(VolumeScale.MAX_RECONNECT_GAIN)}. Bit-perfect activates only with verified hardware attenuation and unchanged PCM. Remove your earphones for the initial test. DSP is restored when switched off.",
                "SONIQ временно отключит DSP и ограничит уровень до ${gainLabel(VolumeScale.MAX_RECONNECT_GAIN)}. Bit-perfect активируется лишь при подтверждённой аппаратной громкости и неизменном PCM. Сними наушники для первого теста. DSP вернётся после выключения."))},
            confirmButton={TextButton(enabled=canEnable,onClick={
                confirm=false
                if(!m.studio.engine.setBitPerfectRequested(true)) m.notice.value=localized("USB output changed; Bit-perfect was not requested.","Вывод USB изменился; Bit-perfect не запрошен.")
            }){Text(localized("Request", "Запросить"))}},dismissButton={TextButton(onClick={confirm=false}){Text(localized("Cancel","Отмена"))}})
    }
}

// Limit abrupt increases above the quiet startup region; this is a gain guard, not an SPL estimate.
internal fun needsGainConfirmation(before: Float, after: Float) = after > .016f && after > 2f * before

private fun gainLabel(gain: Float): String = when {
    !gain.isFinite() || gain < 0f -> "—"
    gain == 0f -> localized("Mute", "Без звука")
    else -> String.format(Locale.ROOT, "%.1f dB", VolumeScale.db(gain))
}

@Composable private fun VolumePanel(m: StudioModel, opts: EngineOptions, report: EngineReport) {
    val direct = opts.usbProfile || opts.mode == EngineMode.UsbDirect || report.snapshot?.optString("active_sink") == "UsbUac"
    val names = mapOf(LevelMode.SystemPassthrough to localized("System","Системная"),
        LevelMode.Software to localized("Software","Программная"), LevelMode.UsbHardware to localized("DAC hardware","Аппаратная ЦАП"))
    val choices = LevelMode.entries.filterNot { direct && it == LevelMode.SystemPassthrough }
    EnginePanel(localized("Volume","Громкость")) {
        opts.profileName?.let { Info(localized("Device profile","Профиль устройства"), it) }
        OptionMenu(localized("Control","Управление"), names.getValue(opts.volumeMode),choices.map { names.getValue(it) },enabled=!opts.bitPerfectRequested) { index ->
            m.studio.engine.change { it.selectVolumeMode(choices[index]) }
        }
        if (opts.volumeMode == LevelMode.SystemPassthrough) {
            Label(localized("Use the phone’s media volume buttons.", "Регулируй громкость кнопками телефона."), lines=3)
        } else {
            var drag by remember(opts.volume) { mutableStateOf<Float?>(null) }
            var pending by remember(opts.volume) { mutableStateOf<Float?>(null) }
            val level = drag ?: VolumeScale.position(opts.volume)
            val requested = drag?.let { VolumeScale.gain(it) } ?: opts.volume
            val label = localized("Volume level", "Уровень громкости")
            val maxPosition = if(opts.bitPerfectRequested) VolumeScale.position(VolumeScale.MAX_RECONNECT_GAIN) else 100f
            Info(label, "${level.roundToInt()}% · ${gainLabel(requested)}")
            Slider(value = level.coerceIn(0f,100f), valueRange = 0f..100f,
                modifier = Modifier.semantics { contentDescription = label },
                onValueChange = { drag = it.coerceAtMost(maxPosition) }, onValueChangeFinished = {
                    drag?.let { v ->
                        val g = VolumeScale.gain(v)
                        // A stray tap must not jump straight from sensitive-IEM levels to near full output.
                        if (direct && needsGainConfirmation(opts.volume, g)) pending = g
                        else m.studio.engine.change { it.copy(volume = g) }
                    }
                    drag = null
                })
            Row(Modifier.fillMaxWidth().padding(horizontal=8.dp),horizontalArrangement=Arrangement.SpaceBetween) {
                listOf(0,25,50,75,100).forEach { percent ->
                    Column(horizontalAlignment=Alignment.CenterHorizontally,verticalArrangement=Arrangement.spacedBy(3.dp)) {
                        Box(Modifier.width(1.dp).height(5.dp).background(Muted))
                        Text("$percent%",color=Soft,fontSize=10.sp)
                    }
                }
            }
            Label(localized("0% = mute. Scale is perceptual, dB is the requested gain.", "0% = без звука. Шкала логарифмическая, дБ — заданное усиление."),lines=3,size=11)
            if(opts.bitPerfectRequested) Label(localized("Safe testing cap: ${maxPosition.roundToInt()}%", "Безопасный предел для проверки: ${maxPosition.roundToInt()}%"),lines=2,size=12)
            if(opts.volumeMode==LevelMode.UsbHardware && report.snapshot?.optBoolean("usb_hardware_verified")==true)
                Info(localized("Measured DAC gain", "Уровень ЦАП по обратному чтению"),dBField(report.snapshot,"usb_hw_volume_db"))
            if (report.snapshot?.optBoolean("volume_fallback") == true)
                Label(engineReason("using software gain"),lines=3)
            pending?.let { target -> AlertDialog(onDismissRequest={pending=null},containerColor=Panel,
                title={Text(localized("Raise DAC level?", "Увеличить громкость?"))},
                text={Text(localized("Large increase: ", "Большой скачок: ") +
                    "${VolumeScale.position(opts.volume).roundToInt()}% (${gainLabel(opts.volume)}) → ${VolumeScale.position(target).roundToInt()}% (${gainLabel(target)})")},
                confirmButton={TextButton(onClick={m.studio.engine.change { it.copy(volume=target) }; pending=null}) {
                    Text(localized("Increase", "Увеличить")) }},
                dismissButton={TextButton(onClick={pending=null}) { Text(localized("Cancel","Отмена")) }}) }
        }
    }
}

@Composable private fun EnginePanel(label: String, content: @Composable ColumnScope.() -> Unit) {
    Surface(Modifier.fillMaxWidth(),shape = Shape,color = Panel) {
        Column(Modifier.padding(16.dp),verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(label,color = Paper,fontSize = 17.sp)
            HorizontalDivider(color = Line); content()
        }
    }
}
@Composable private fun Info(name: String,value: String) {
    Row(Modifier.fillMaxWidth(),horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(name,Modifier.weight(.45f),color = Muted,fontSize = 13.sp)
        Text(value,Modifier.weight(.55f),color = Paper,fontSize = 14.sp)
    }
}
@Composable private fun PathPanel(m: StudioModel) {
    val report by m.studio.engine.report.collectAsStateWithLifecycle()
    val legacy by m.studio.output.collectAsStateWithLifecycle()
    val j = report.snapshot
    EnginePanel(localized("Playback signal path","Тракт воспроизведения")) {
        Info(localized("Output","Вывод"), if (report.native) sinkLabel(j.field("active_sink")) else "Media3")
        if (!report.native) {
            Info(localized("Route","Маршрут"),displayLabel(legacy.route))
            Info(localized("Output PCM","Выходной PCM"),legacy.stream ?: "—")
            Info("Bit-perfect",localized("Not verified","Не подтверждён"))
        } else {
            val src = j?.optJSONObject("source_format")
            Info(localized("State","Состояние"),stateLabel(j.field("state")))
            Info(localized("Position / duration","Позиция / длина"),time(j?.optLong("position_ms")) + " / " + time(j?.optLong("duration_ms")))
            Info(localized("Source codec","Кодек"),src.field("codec"))
            Info(localized("Source PCM","Исходный PCM"),if(src==null) "—" else "${src.field("sample_rate")} Hz · ${src.field("bit_depth")} bit · ${src.field("channels")} ch")
            Info(localized("Bitrate","Битрейт"),src.field("bitrate_kbps") + " kbps")
            Info(localized("Output PCM","Выходной PCM"), nativeStreamLabel(j))
            Info("Bit-perfect", nativeBitPerfectLabel(j))
            if(j.field("active_sink")=="UsbUac") {
                Info(localized("Bit-perfect requested", "Bit-perfect запрошен"), if(j?.optBoolean("bit_perfect_requested")==true) localized("Yes", "Да") else localized("No", "Нет"))
                Info(localized("DAC volume control", "Громкость ЦАП"),dacVolumeCapability(j.field("usb_volume_capability")))
                Info(localized("Hardware gain verified", "Аппаратный уровень подтверждён"),if(j?.optBoolean("usb_hardware_verified")==true) localized("Yes", "Да") else localized("No", "Нет"))
            }
            val rates = j?.optJSONArray("device_supported_rates")
            Info(localized("DAC rates (Hz)","Частоты ЦАП (Гц)"),rates?.let { a -> (0 until a.length()).joinToString(" · ") { a.getString(it) } }?.ifEmpty { "—" } ?: "—")
            val stages = j?.optJSONObject("dsp_active_stages")
            Info("DSP",listOf("replay_gain" to "ReplayGain","peq" to "PEQ","resampler" to localized("Resampler","Ресемплер"),
                "limiter" to localized("Limiter","Лимитер"),"software_volume" to localized("Volume","Громкость"))
                .filter { stages?.optBoolean(it.first) == true }.joinToString(" · ") { it.second }.ifEmpty { "—" })
            Info(localized("DSP preamp","Предусиление DSP"), dBField(j, "applied_preamp_db"))
            val applied = j?.optDouble("applied_volume_linear")?.takeIf { it.isFinite() }
            Info(localized("Software volume","Программный уровень"), applied?.let { gainLabel(it.toFloat()) } ?: "—")
            Info(localized("Underruns / clipped","Недогрузки / клиппинг"),j.field("underrun_count") + " / " + j.field("clipped_samples_count"))
            Info(localized("Hardware volume","Громкость ЦАП"),dBField(j,"usb_hw_volume_db"))
            j?.optJSONObject("usb_diagnostics")?.let { UsbDiagnostics(it) }
            j?.takeUnless { it.isNull("last_usb_fault") }?.optString("last_usb_fault")?.takeIf { it.isNotBlank() }?.let {
                Info(localized("Last USB fault","Последний сбой USB"), engineReason(it))
            }
        }
        if (j?.optBoolean("usb_paused") == true) Label(usbPausedMessage(), lines=5)
        engineNotices(report).forEach { Info(localized("Notice","Сообщение"),it) }
    }
}
private fun dBField(j: JSONObject?, key: String): String = j?.optDouble(key)?.takeIf { it.isFinite() }
    ?.let { String.format(Locale.ROOT, "%.1f dB", it) } ?: "—"

internal fun sinkLabel(sink: String): String = when (sink) {
    "UsbUac" -> "USB Direct · UAC"
    "OboeAAudio" -> "Oboe · AAudio"
    "OboeOpenSLES" -> "Oboe · OpenSL ES"
    "LegacyMedia3" -> "Media3"
    else -> displayLabel(sink)
}

internal fun nativePcmLabel(out: JSONObject?): String? {
    if (out == null) return null
    val hz = out.optInt("sample_rate")
    if (hz <= 0) return null
    val bits = when (val format = out.field("sample_format")) {
        "I16" -> "PCM 16"
        "I24Packed" -> "PCM 24"
        "I32" -> "PCM 32"
        "F32" -> "Float 32"
        else -> format
    }
    val ch = out.optInt("channels")
    return listOfNotNull(studio.pureblack.playback.rateKhz(hz) + " kHz", bits.takeUnless { it == "—" },
        if (ch > 0) localized("$ch ch.", "$ch кан.") else null).joinToString(" · ")
}

@Composable private fun UsbDiagnostics(d: JSONObject) {
    var expanded by rememberSaveable { mutableStateOf(false) }
    HorizontalDivider(color=Line)
    Info(localized("Packet errors / short","Ошибки / короткие пакеты"), d.field("packet_errors") + " / " + d.field("short_packets"))
    TextButton(onClick={expanded=!expanded}) {
        Text(if(expanded) localized("Hide USB details", "Скрыть детали USB") else localized("USB timing and packets", "Тайминг и пакеты USB"))
    }
    if (!expanded) return
    Info(localized("Transfer errors","Ошибки передачи"), d.field("transfer_errors"))
    Info(localized("Feedback: accepted / rejected","Обратная связь: принято / отклонено"), d.field("feedback_ok") + " / " + d.field("feedback_rejected"))
    if(!d.isNull("feedback_min_hz") && !d.isNull("feedback_max_hz"))
        Info(localized("Feedback range (Hz)", "Частота по обратной связи (Гц)"), d.field("feedback_min_hz") + " … " + d.field("feedback_max_hz"))
    Info(localized("Scheduled frames","Запланировано кадров"), d.field("scheduled_frames"))
    Info(localized("Queue / longest refill gap (µs)", "Очередь / макс. пауза подачи (мкс)"), d.field("queue_us") + " / " + d.field("max_refill_gap_us"))
    Info(localized("Endpoint / alternate setting","Endpoint / настройка интерфейса"), d.field("endpoint") + " / " + d.field("alt_setting"))
    Info(localized("Interval (µs)","Интервал (мкс)"), d.field("interval_us"))
    Info(localized("Sample bits / slot bytes","Биты отсчёта / байты слота"), d.field("bits") + " / " + d.field("slot_bytes"))
}

@Composable private fun OptionMenu(label: String,selected: String,options: List<String>,enabled: Boolean=true,select: (Int) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(Modifier.fillMaxWidth().clickable(enabled && options.isNotEmpty()) { open = true }.padding(vertical = 8.dp),verticalAlignment = Alignment.CenterVertically) {
            Text(label,Modifier.weight(1f),color = Soft,fontSize = 14.sp)
            Text(selected,modifier=Modifier.weight(1f,fill=false),color = if(enabled) Paper else Muted,maxLines=2,overflow=TextOverflow.Ellipsis)
            Icon(Icons.Rounded.ArrowDropDown,null)
        }
        DropdownMenu(open && enabled,{open=false},containerColor = Panel) {
            options.forEachIndexed { i,s -> DropdownMenuItem(text = { Text(s) },onClick = { open=false;select(i) }) }
        }
    }
}
@Composable private fun ToggleRow(name: String,value: Boolean,enabled:Boolean=true,change: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth(),verticalAlignment = Alignment.CenterVertically) {
        Text(name,Modifier.weight(1f),color = Soft,fontSize = 14.sp)
        Switch(checked = value,onCheckedChange = change,enabled=enabled,modifier=Modifier.semantics{contentDescription=name})
    }
}
@Composable private fun TuningSlider(name: String,value: Float,range: ClosedFloatingPointRange<Float>,unit: String,change: (Float) -> Unit) {
    var drag by remember(value) { mutableFloatStateOf(value) }
    Info(name,String.format(Locale.ROOT,"%.1f %s",drag,unit))
    Slider(value = drag.coerceIn(range),onValueChange = { drag=it },valueRange = range,onValueChangeFinished = { change(drag) })
}
@Composable private fun DspPanel(m: StudioModel,opts: EngineOptions,report: EngineReport) {
    val d=opts.dsp
    fun edit(block: (DspOptions) -> DspOptions) = m.studio.engine.change { it.copy(dsp = block(it.dsp)) }
    NamedPresets(m,opts)
    var editing by rememberSaveable { mutableIntStateOf(-1) }
    EnginePanel(localized("Parametric EQ","Параметрический EQ")) {
        ToggleRow(localized("Enabled","Включён"),d.eq) { v -> edit { it.copy(eq=v) } }
        ToggleRow(localized("Auto preamp","Автопредусиление"),d.automatic) { v -> edit { it.copy(automatic=v) } }
        EqGraph(d,report.snapshot?.optJSONObject("source_format")?.optInt("sample_rate")?.takeIf{it>0}) { editing=it }
        d.bands.forEachIndexed { i,b ->
            Row(Modifier.fillMaxWidth().clickable { editing=i }.padding(vertical = 6.dp),verticalAlignment = Alignment.CenterVertically) {
                Text(String.format(Locale.ROOT,"%02d",i+1),color=Muted,modifier = Modifier.padding(end=12.dp))
                Column(Modifier.weight(1f)) {
                    Text("${b.hz.toInt()} Hz · ${filterName(b.kind)}",color = if (b.enabled) Paper else Soft)
                    Label(if(b.kind in listOf("LowPass","HighPass")) String.format(Locale.ROOT,"Q %.2f",b.q) else String.format(Locale.ROOT,"%+.1f dB   ·   Q %.2f",b.gain,b.q))
                }
                Icon(Icons.Rounded.Edit,localized("Edit band","Изменить полосу"),tint = Soft)
            }
        }
        if(d.bands.size < 10) TextButton(onClick = { edit { it.copy(bands = it.bands+EqBand(hz=1000f)) }; editing=d.bands.size }) { Text(localized("Add band","Добавить полосу")) }
        ToggleRow(localized("Soft limiter","Мягкий лимитер"),d.limiter) { v -> edit { it.copy(limiter=v) } }
    }
    if (editing in d.bands.indices) BandDialog(editing,d.bands[editing], d.bands.size>5,
        { editing=-1 },{ band -> val n=editing;edit { o->o.copy(bands=o.bands.toMutableList().apply { set(n,band) }) };editing=-1 },
        { val n=editing;edit { o->o.copy(bands=o.bands.filterIndexed { i,_->i!=n }) };editing=-1 })
    EnginePanel("ReplayGain") {
        val modes = listOf("Off","Track","Album");val labels = listOf(localized("Off","Выкл."),localized("Track","Трек"),localized("Album","Альбом"))
        OptionMenu(localized("Mode","Режим"),labels[modes.indexOf(d.replay).coerceAtLeast(0)],labels) { i -> edit { it.copy(replay = modes[i]) } }
        TuningSlider(localized("Preamp","Предусиление"),d.preamp,-60f..60f,"dB") { v -> edit { it.copy(preamp = v) } }
        TuningSlider(localized("When tags missing","Если тегов нет"),d.fallback,-60f..60f,"dB") { v -> edit { it.copy(fallback=v) } }
        ToggleRow(localized("Prevent clipping","Защита от клиппинга"),d.prevent) { v -> edit { it.copy(prevent=v) } }
    }
    Presets(m,d)
}
private fun filterName(kind: String) = when(kind) {
    "Peak" -> localized("Peak / bell", "Колокольный")
    "LowShelf" -> localized("Low shelf", "Низкая полка")
    "HighShelf" -> localized("High shelf", "Высокая полка")
    "LowPass" -> localized("Low-pass", "ФНЧ")
    "HighPass" -> localized("High-pass", "ФВЧ")
    else -> kind
}

@Composable private fun BandDialog(i: Int,b: EqBand,removable: Boolean,close: ()->Unit,apply:(EqBand)->Unit,remove:()->Unit) {
    var hz by remember(b){mutableStateOf(b.hz.toString())}; var gain by remember(b){mutableStateOf(b.gain.toString())}
    var q by remember(b){mutableStateOf(b.q.toString())};var kind by remember(b){mutableStateOf(b.kind)};var enabled by remember(b){mutableStateOf(b.enabled)}
    val kinds=listOf("Peak","LowShelf","HighShelf","LowPass","HighPass")
    fun num(s:String)=s.replace(',','.').toFloatOrNull() ?: Float.NaN
    val hasGain=kind !in listOf("LowPass","HighPass")
    val valid = num(hz) in 20f..20000f && (!hasGain || num(gain) in -18f..18f) && num(q) in .1f..18f
    fun value(s: String, default: Float, lo: Float, hi: Float) = num(s).takeIf { it.isFinite() }?.coerceIn(lo,hi) ?: default
    AlertDialog(onDismissRequest=close, containerColor=Panel,title={Text(localized("Band","Полоса")+" ${i+1}")},
        text={Column(Modifier.verticalScroll(rememberScrollState()),verticalArrangement=Arrangement.spacedBy(4.dp)) {
            ToggleRow(localized("Enabled","Включена"),enabled){enabled=it}
            OptionMenu(localized("Filter","Фильтр"),filterName(kind),kinds.map(::filterName)){kind=kinds[it]}
            OutlinedTextField(hz,{hz=it},label={Text(localized("Frequency · Hz", "Частота · Гц"))},singleLine=true,
                isError=num(hz) !in 20f..20000f)
            Slider(value=log10(value(hz,1000f,20f,20_000f)),onValueChange={hz=10f.pow(it).roundToInt().coerceIn(20,20000).toString()},
                valueRange=log10(20f)..log10(20_000f),modifier=Modifier.semantics{contentDescription=localized("Frequency", "Частота")})
            if(hasGain) {
                OutlinedTextField(gain,{gain=it},label={Text(localized("Gain · −18…+18 dB", "Усиление · −18…+18 дБ"))},singleLine=true,
                    isError=num(gain) !in -18f..18f)
                Slider(value=value(gain,0f,-18f,18f),onValueChange={gain=String.format(Locale.ROOT,"%.1f",it)},valueRange=-18f..18f,
                    modifier=Modifier.semantics{contentDescription=localized("Gain", "Усиление")})
            }
            OutlinedTextField(q,{q=it},label={Text("Q · 0.1–18")},singleLine=true,isError=num(q) !in .1f..18f)
            Slider(value=ln(value(q,.707f,.1f,18f)),onValueChange={q=String.format(Locale.ROOT,"%.2f",exp(it).coerceIn(.1f,18f))},
                valueRange=ln(.1f)..ln(18f),modifier=Modifier.semantics{contentDescription="Q"})
            if(removable) TextButton(onClick=remove){Text(localized("Remove band","Удалить полосу"))}
        }},confirmButton={TextButton(enabled=valid,onClick={apply(EqBand(enabled,kind,num(hz),if(hasGain)num(gain) else 0f,num(q)))}){Text(localized("Apply","Применить"))}},
        dismissButton={TextButton(onClick=close){Text(localized("Cancel","Отмена"))}})
}
@Composable private fun NamedPresets(m:StudioModel,opts: EngineOptions) {
    val engine=m.studio.engine
    val presets by engine.presets.collectAsStateWithLifecycle()
    val selected by engine.selectedPreset.collectAsStateWithLifecycle()
    var save by rememberSaveable { mutableStateOf(false) }
    var name by rememberSaveable { mutableStateOf("") }
    var remove by rememberSaveable { mutableStateOf<String?>(null) }
    val custom=localized("Custom", "Свой")
    EnginePanel(localized("DSP / EQ presets", "Пресеты DSP / EQ")) {
        OptionMenu(localized("Current preset", "Текущий пресет"),selected ?: custom,presets.map { it.name }) { i ->
            if(!engine.applyPreset(presets[i].name)) m.notice.value=localized("Preset is no longer available", "Пресет больше не доступен")
        }
        opts.profileName?.let { Info(localized("Current device", "Текущее устройство"),it) }
        Label(localized("Includes EQ, preamp, ReplayGain and limiter settings.","Сохраняются EQ, предусиление, ReplayGain и лимитер."),lines=2,size=11)
        Label(if(opts.profileName==null) localized("Choose a preset while listening through your output to remember it for that device.","Выбери пресет во время прослушивания через устройство, чтобы запомнить его для этого вывода.")
            else localized("Presets are remembered for the output device. Name them after headphones (e.g. Cadenza II); analog IEMs connected to the same DAC must be selected manually.","Пресеты запоминаются для устройства вывода. Назови их по наушникам (например, Cadenza II); разные IEM на одном ЦАП выбирай вручную."),lines=5,size=12)
        Row(horizontalArrangement=Arrangement.spacedBy(8.dp),verticalAlignment=Alignment.CenterVertically) {
            TextButton(onClick={name=selected.orEmpty();save=true}){Text(localized("Save as…", "Сохранить как…"))}
            TextButton(enabled=selected!=null && presets.any{it.name==selected},onClick={remove=selected}) {Text(localized("Delete", "Удалить"))}
        }
        if(save) {
            val trimmed=name.trim()
            val replaces=presets.any{it.name.equals(trimmed,true)}
            AlertDialog(onDismissRequest={save=false},containerColor=Panel,title={Text(localized("Name this preset", "Название пресета"))},
                text={Column(verticalArrangement=Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(name,{name=it.take(64)},label={Text(localized("Name", "Название"))},singleLine=true)
                    if(replaces) Label(localized("A preset with this name exists. Saving will replace its DSP settings.", "Такой пресет уже есть. Сохранение заменит его настройки DSP."),lines=4,size=12)
                }},confirmButton={TextButton(enabled=trimmed.isNotBlank(),onClick={
                    if(engine.savePreset(trimmed)) save=false else m.notice.value=localized("Could not save preset. Check the name or preset limit.","Не удалось сохранить пресет. Проверь название или лимит пресетов.")
                }) {Text(if(replaces)localized("Replace", "Заменить") else localized("Save", "Сохранить"))}},
                dismissButton={TextButton(onClick={save=false}){Text(localized("Cancel","Отмена"))}})
        }
        remove?.let { title -> AlertDialog(onDismissRequest={remove=null},containerColor=Panel,
            title={Text(localized("Delete preset?", "Удалить пресет?"))},text={Text(title)},confirmButton={TextButton(onClick={
                if(!engine.deletePreset(title)) m.notice.value=localized("Could not delete preset", "Не удалось удалить пресет")
                remove=null
            }){Text(localized("Delete", "Удалить"))}},dismissButton={TextButton(onClick={remove=null}){Text(localized("Cancel","Отмена"))}}) }
    }
}

@Composable private fun Presets(m:StudioModel,d:DspOptions) {
    val ctx=LocalContext.current; val scope=rememberCoroutineScope()
    val import=rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()){uri->
        if(uri!=null) scope.launch {
            runCatching { withContext(Dispatchers.IO) {
                val text=requireNotNull(ctx.contentResolver.openInputStream(uri)).bufferedReader().use { r ->
                    val b=CharArray(65537); var n=0
                    while (n<b.size) { val read=r.read(b,n,b.size-n);if(read<0)break;n+=read }
                    require(n<b.size){"Preset exceeds 64 KiB"};String(b,0,n)
                }
                val result=JSONObject(NativeBindings.nImportPreset(text))
                require(!result.has("error")){result.optString("error")};DspOptions.read(result.getJSONObject("config"))
            } }.onSuccess { imported -> m.studio.engine.change { o->o.copy(dsp=o.dsp.copy(eq=imported.eq,bands=imported.bands,preamp=imported.preamp)) } }
                .onFailure { m.notice.value=it.message }
        }
    }
    val export=rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/plain")){uri->
        if(uri!=null) scope.launch {
            runCatching { withContext(Dispatchers.IO) {
                val result=JSONObject(NativeBindings.nExportPreset(d.json().toString()))
                require(!result.has("error")){result.optString("error")}
                requireNotNull(ctx.contentResolver.openOutputStream(uri,"wt")).bufferedWriter().use { it.write(result.getString("text")) }
            } }.onFailure { m.notice.value=it.message }
        }
    }
    EnginePanel(localized("Equalizer APO presets","Пресеты Equalizer APO")) {
        WideButton(localized("Import preset","Импортировать"),Icons.Rounded.FolderOpen){import.launch(arrayOf("text/*","application/octet-stream"))}
        WideButton(localized("Export preset","Экспортировать"),Icons.Rounded.Save){export.launch("SONIQ-EQ.txt")}
    }
}
