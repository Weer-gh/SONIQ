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
private fun reason(key: String) = when (key) {
    "Active" -> localized("Active","Активен")
    "NoSource" -> localized("No track loaded","Нет источника")
    "SampleRateMismatch" -> localized("Sample rates differ","Частоты не совпадают")
    "FormatConverted" -> localized("Sample format converted","Преобразован формат")
    "DspEnabled" -> localized("DSP changes samples","Включена обработка DSP")
    "ResamplerActive" -> localized("Resampling active","Активен ресемплер")
    "UsbPermissionMissing" -> localized("No USB permission","Нет разрешения USB")
    "UsbDescriptorUnsupported" -> localized("USB format unsupported","Формат USB не поддерживается")
    "FirmwareFallback" -> localized("System fallback","Резервный вывод")
    "UnverifiedRoute" -> localized("Route not verifiable","Тракт не подтверждён")
    "SoftwareVolume" -> localized("Software volume","Программная громкость")
    "StreamTransition" -> localized("Track transition","Смена трека")
    "EngineUnavailable" -> localized("Native library unavailable. Using Media3.","Нативная библиотека недоступна. Используется Media3.")
    "UsbDeviceMissing" -> localized("No USB audio DAC connected","USB-ЦАП не подключён")
    "AudioFocusDenied" -> localized("Audio focus denied","Нет аудиофокуса")
    "UsbOpenFailed" -> localized("Could not open DAC","Не удалось открыть ЦАП")
    else -> key
}
private fun stateLabel(key:String) = when(key) {
    "Idle" -> localized("Idle","Остановлен")
    "Loading" -> localized("Loading","Загрузка")
    "Playing" -> localized("Playing","Воспроизведение")
    "Paused" -> localized("Paused","Пауза")
    "Buffering" -> localized("Buffering","Буферизация")
    "Error" -> localized("Error","Ошибка")
    else -> key
}
private fun JSONObject?.field(k: String) = this?.takeUnless { it.isNull(k) }?.opt(k)?.toString() ?: "—"

@Composable fun EngineScreen(m: StudioModel, back: () -> Unit) {
    val opts by m.studio.engine.options.collectAsStateWithLifecycle()
    var confirmDirectVolume by rememberSaveable { mutableStateOf(false) }
    var tab by rememberSaveable { mutableIntStateOf(0) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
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
                        Row(Modifier.fillMaxWidth().clickable(enabled) { m.studio.engine.change { it.selectMode(mode) } },
                            verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(selected = opts.mode == mode,enabled = enabled,onClick = null, modifier = Modifier.padding(12.dp))
                            Text(modeName(mode),color = if (enabled) Paper else Muted,modifier = Modifier.padding(vertical = 10.dp))
                        }
                    }
                    Label(if (!NativeBindings.available) reason("EngineUnavailable") else
                        localized("USB Direct is experimental. If the DAC is unavailable, the native engine can use Oboe.",
                            "USB Direct экспериментален. Если ЦАП недоступен, нативный движок может перейти на Oboe."),lines = 5)
                    NativeBindings.loadError?.let { error ->
                        Label(localized("Engine load error (not a USB connection issue):",
                            "Ошибка загрузки движка (не связана с подключением USB):") + " " + error, lines = 6)
                    }
                    if (opts.mode in listOf(EngineMode.Auto,EngineMode.UsbDirect)) WideButton(localized("Connect USB DAC","Подключить USB-ЦАП"),
                        Icons.Rounded.Usb, click = m::requestEngineUsb)
                }
                if (opts.mode != EngineMode.LegacyMedia3 && NativeBindings.available) EnginePanel(localized("Volume","Громкость")) {
                    val names = listOf(localized("System","Системная"), localized("Software","Программная"), localized("DAC hardware","Аппаратная ЦАП"))
                    OptionMenu(localized("Control","Управление"),names[opts.volumeMode.ordinal],names) { i ->
                        if (i==LevelMode.SystemPassthrough.ordinal && opts.mode in listOf(EngineMode.Auto,EngineMode.UsbDirect))
                            confirmDirectVolume=true
                        else m.studio.engine.change { it.copy(volumeMode = LevelMode.entries[i],volume = minOf(.1f,it.volume)) }
                    }
                    OptionMenu(localized("Resampler quality","Качество ресемплера"),opts.quality,listOf("Balanced","High")) { i ->
                        m.studio.engine.change { it.copy(quality=if (i==1) "High" else "Balanced") }
                    }
                    if (opts.volumeMode != LevelMode.SystemPassthrough) TuningSlider(localized("Level","Уровень"),
                        opts.volume*100,0f..100f,"%") { v -> m.studio.engine.change { it.copy(volume = v/100) } }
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
    if(confirmDirectVolume) AlertDialog(onDismissRequest={confirmDirectVolume=false},containerColor=Panel,
        title={Text(localized("Use passthrough?","Включить сквозной режим?"))},
        text={Text(localized("Direct USB bypasses the system mixer. Android volume buttons may not lower the level. Turn your DAC down first.",
            "Прямой USB обходит системный микшер. Кнопки громкости Android могут не уменьшать уровень. Сначала убавь громкость на ЦАПе."))},
        confirmButton={TextButton(onClick={m.studio.engine.change { it.copy(volumeMode=LevelMode.SystemPassthrough) };confirmDirectVolume=false}){
            Text(localized("Use passthrough","Включить"))}},
        dismissButton={TextButton(onClick={confirmDirectVolume=false}){Text(localized("Cancel","Отмена"))}})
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
    EnginePanel(localized("Live signal path","Тракт в реальном времени")) {
        Info(localized("Output","Вывод"), if (report.native) j.field("active_sink") else "LegacyMedia3")
        if (!report.native) {
            Info(localized("Route","Маршрут"),displayLabel(legacy.route))
            Info(localized("Output PCM","Выходной PCM"),legacy.stream ?: "—")
            Info("Bit-perfect",localized("Not verified","Не подтверждён"))
        } else {
            val src = j?.optJSONObject("source_format"); val out = j?.optJSONObject("output_format")
            Info(localized("State","Состояние"),stateLabel(j.field("state")))
            Info(localized("Position / duration","Позиция / длина"),time(j?.optLong("position_ms")) + " / " + time(j?.optLong("duration_ms")))
            Info(localized("Source codec","Кодек"),src.field("codec"))
            Info(localized("Source PCM","Исходный PCM"),if(src==null) "—" else "${src.field("sample_rate")} Hz · ${src.field("bit_depth")} bit · ${src.field("channels")} ch")
            Info(localized("Bitrate","Битрейт"),src.field("bitrate_kbps") + " kbps")
            Info(localized("Output PCM","Выходной PCM"), if(out==null) "—" else "${out.field("sample_rate")} Hz · ${out.field("sample_format")} · ${out.field("channels")} ch")
            val bit = j?.optJSONObject("bit_perfect_status")
            Info("Bit-perfect", if (bit?.optString("status") == "Active") reason("Active") else reason(bit.field("reason")))
            val rates = j?.optJSONArray("device_supported_rates")
            Info(localized("DAC rates (Hz)","Частоты ЦАП (Гц)"),rates?.let { a -> (0 until a.length()).joinToString(" · ") { a.getString(it) } }?.ifEmpty { "—" } ?: "—")
            val stages = j?.optJSONObject("dsp_active_stages")
            Info("DSP",listOf("replay_gain" to "ReplayGain","peq" to "PEQ","resampler" to localized("Resampler","Ресемплер"),
                "limiter" to localized("Limiter","Лимитер"),"software_volume" to localized("Volume","Громкость"))
                .filter { stages?.optBoolean(it.first) == true }.joinToString(" · ") { it.second }.ifEmpty { "—" })
            Info(localized("Applied gain","Усиление"),j.field("applied_preamp_db") + " dB")
            Info(localized("Underruns / clipped","Недогрузки / клиппинг"),j.field("underrun_count") + " / " + j.field("clipped_samples_count"))
            Info(localized("Hardware volume","Громкость ЦАП"),j.field("usb_hw_volume_db") + " dB")
        }
        listOfNotNull(report.issue,j?.takeUnless { it.isNull("warning") }?.getString("warning"),j?.optJSONObject("last_error")?.optString("message")).distinct().forEach {
            Info(localized("Notice","Сообщение"),reason(it))
        }
    }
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
