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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.*
import org.json.JSONObject
import studio.pureblack.*
import studio.pureblack.engine.*
import java.util.Locale

private fun modeName(mode: EngineMode) = when (mode) {
    EngineMode.LegacyMedia3 -> localized("Standard · Media3","Стандартный · Media3")
    EngineMode.Auto -> localized("Automatic · USB / Oboe","Автоматический · USB / Oboe")
    EngineMode.Oboe -> localized("System audio · Oboe","Системный звук · Oboe")
    EngineMode.UsbDirect -> "USB Direct"
}
internal fun engineReason(key: String): String = when (key) {
    "Active" -> localized("Active","Активен")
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
                    key(opts.profileName, opts.usbProfile, opts.mode, opts.volumeMode) { VolumePanel(m, opts, report) }
                    EnginePanel(localized("Sample rate conversion","Преобразование частоты")) {
                        val labels = listOf(localized("Balanced","Баланс"), localized("High","Высокое"))
                        OptionMenu(localized("Quality","Качество"), labels[if (opts.quality=="High") 1 else 0], labels) { i ->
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
            else DspPanel(m,opts.dsp)
        }
        Spacer(Modifier.height(20.dp))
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
        OptionMenu(localized("Control","Управление"), names.getValue(opts.volumeMode),choices.map { names.getValue(it) }) { index ->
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
            Info(label, gainLabel(requested))
            Slider(value = level.coerceIn(0f,100f), valueRange = 0f..100f,
                modifier = Modifier.semantics { contentDescription = label },
                onValueChange = { drag = it }, onValueChangeFinished = {
                    drag?.let { v ->
                        val g = VolumeScale.gain(v)
                        // A stray tap must not jump straight from sensitive-IEM levels to near full output.
                        if (direct && needsGainConfirmation(opts.volume, g)) pending = g
                        else m.studio.engine.change { it.copy(volume = g) }
                    }
                    drag = null
                })
            if (report.snapshot?.optBoolean("volume_fallback") == true)
                Label(engineReason("using software gain"),lines=3)
            pending?.let { target -> AlertDialog(onDismissRequest={pending=null},containerColor=Panel,
                title={Text(localized("Raise DAC level?", "Увеличить громкость?"))},
                text={Text(localized("Large increase: ", "Большой скачок: ") + gainLabel(opts.volume) + " → " + gainLabel(target))},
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

@Composable private fun OptionMenu(label: String,selected: String,options: List<String>,select: (Int) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(Modifier.fillMaxWidth().clickable { open = true }.padding(vertical = 8.dp),verticalAlignment = Alignment.CenterVertically) {
            Text(label,Modifier.weight(1f),color = Soft,fontSize = 14.sp); Text(selected,color = Paper)
            Icon(Icons.Rounded.ArrowDropDown,null)
        }
        DropdownMenu(open,{open=false},containerColor = Panel) {
            options.forEachIndexed { i,s -> DropdownMenuItem(text = { Text(s) },onClick = { open=false;select(i) }) }
        }
    }
}
@Composable private fun ToggleRow(name: String,value: Boolean,change: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth(),verticalAlignment = Alignment.CenterVertically) {
        Text(name,Modifier.weight(1f),color = Soft,fontSize = 14.sp)
        Switch(checked = value,onCheckedChange = change)
    }
}
@Composable private fun TuningSlider(name: String,value: Float,range: ClosedFloatingPointRange<Float>,unit: String,change: (Float) -> Unit) {
    var drag by remember(value) { mutableFloatStateOf(value) }
    Info(name,String.format(Locale.ROOT,"%.1f %s",drag,unit))
    Slider(value = drag.coerceIn(range),onValueChange = { drag=it },valueRange = range,onValueChangeFinished = { change(drag) })
}
@Composable private fun DspPanel(m: StudioModel,d: DspOptions) {
    fun edit(block: (DspOptions) -> DspOptions) = m.studio.engine.change { it.copy(dsp = block(it.dsp)) }
    EnginePanel("ReplayGain") {
        val modes = listOf("Off","Track","Album");val labels = listOf(localized("Off","Выкл."),localized("Track","Трек"),localized("Album","Альбом"))
        OptionMenu(localized("Mode","Режим"),labels[modes.indexOf(d.replay).coerceAtLeast(0)],labels) { i -> edit { it.copy(replay = modes[i]) } }
        TuningSlider(localized("Preamp","Предусиление"),d.preamp,-60f..60f,"dB") { v -> edit { it.copy(preamp = v) } }
        TuningSlider(localized("When tags missing","Если тегов нет"),d.fallback,-60f..60f,"dB") { v -> edit { it.copy(fallback=v) } }
        ToggleRow(localized("Prevent clipping","Защита от клиппинга"),d.prevent) { v -> edit { it.copy(prevent=v) } }
    }
    var editing by rememberSaveable { mutableIntStateOf(-1) }
    EnginePanel(localized("Parametric EQ","Параметрический EQ")) {
        ToggleRow(localized("Enabled","Включён"),d.eq) { v -> edit { it.copy(eq=v) } }
        ToggleRow(localized("Auto preamp","Автопредусиление"),d.automatic) { v -> edit { it.copy(automatic=v) } }
        d.bands.forEachIndexed { i,b ->
            Row(Modifier.fillMaxWidth().clickable { editing=i }.padding(vertical = 6.dp),verticalAlignment = Alignment.CenterVertically) {
                Text(String.format(Locale.ROOT,"%02d",i+1),color=Muted,modifier = Modifier.padding(end=12.dp))
                Column(Modifier.weight(1f)) {
                    Text("${b.hz.toInt()} Hz · ${b.kind}",color = if (b.enabled) Paper else Soft)
                    Label(String.format(Locale.ROOT,"%+.1f dB   ·   Q %.2f",b.gain,b.q))
                }
                Icon(Icons.Rounded.Edit,localized("Edit band","Изменить полосу"),tint = Soft)
            }
        }
        if(d.bands.size < 10) TextButton(onClick = { edit { it.copy(bands = it.bands+EqBand(hz=1000f)) } }) { Text(localized("Add band","Добавить полосу")) }
        ToggleRow(localized("Soft limiter","Мягкий лимитер"),d.limiter) { v -> edit { it.copy(limiter=v) } }
    }
    if (editing in d.bands.indices) BandDialog(editing,d.bands[editing], d.bands.size>5,
        { editing=-1 },{ band -> val n=editing;edit { o->o.copy(bands=o.bands.toMutableList().apply { set(n,band) }) };editing=-1 },
        { val n=editing;edit { o->o.copy(bands=o.bands.filterIndexed { i,_->i!=n }) };editing=-1 })
    Presets(m,d)
}
@Composable private fun BandDialog(i: Int,b: EqBand,removable: Boolean,close: ()->Unit,apply:(EqBand)->Unit,remove:()->Unit) {
    var hz by remember(b){mutableStateOf(b.hz.toString())}; var gain by remember(b){mutableStateOf(b.gain.toString())}
    var q by remember(b){mutableStateOf(b.q.toString())};var kind by remember(b){mutableStateOf(b.kind)};var enabled by remember(b){mutableStateOf(b.enabled)}
    val kinds=listOf("Peak","LowShelf","HighShelf","LowPass","HighPass")
    fun num(s:String)=s.replace(',','.').toFloatOrNull() ?: Float.NaN
    val valid = num(hz) in 20f..20000f && num(gain) in -18f..18f && num(q) in .1f..18f
    AlertDialog(onDismissRequest=close, containerColor=Panel,title={Text(localized("Band","Полоса")+" ${i+1}")},
        text={Column(Modifier.verticalScroll(rememberScrollState()),verticalArrangement=Arrangement.spacedBy(4.dp)) {
            ToggleRow(localized("Enabled","Включена"),enabled){enabled=it}
            OptionMenu(localized("Filter","Фильтр"),kind,kinds){kind=kinds[it]}
            OutlinedTextField(hz,{hz=it},label={Text("Hz · 20–20000")},singleLine=true)
            OutlinedTextField(gain,{gain=it},label={Text("dB · −18…+18")},singleLine=true)
            OutlinedTextField(q,{q=it},label={Text("Q · 0.1–18")},singleLine=true)
            if(removable) TextButton(onClick=remove){Text(localized("Remove band","Удалить полосу"))}
        }},confirmButton={TextButton(enabled=valid,onClick={apply(EqBand(enabled,kind,num(hz),num(gain),num(q)))}){Text(localized("Apply","Применить"))}},
        dismissButton={TextButton(onClick=close){Text(localized("Cancel","Отмена"))}})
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
