package studio.pureblack.ui

import android.graphics.Paint
import android.graphics.Typeface
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.material3.Text
import studio.pureblack.localized
import studio.pureblack.engine.DspOptions
import kotlin.math.*

private fun frequencyText(hz: Double): String = if (hz >= 1000) "${(hz/1000).let { if(it==it.toInt().toDouble()) it.toInt().toString() else "%.1f".format(java.util.Locale.ROOT,it) }}k" else hz.toInt().toString()
private fun signedDb(db: Int) = if (db > 0) "+$db" else db.toString()

@Composable internal fun EqGraph(d: DspOptions, sourceRate: Int?, onEditBand: (Int) -> Unit) {
    val validSourceRate = sourceRate?.takeIf { it in 8_000..768_000 }
    val rate = validSourceRate ?: 48_000
    val hi = EqResponse.topHz(rate)
    val curve = remember(d.bands,rate) { EqResponse.curve(d.bands,rate) }
    val upper = remember(curve) { maxOf(12, ceil(curve.maxOf { it.db } / 6).toInt() * 6) }
    val lower = remember(curve) { if(curve.minOf { it.db } < -35) -60 else -36 }
    val compressedLow = curve.minOf { it.db } < lower
    val activeCount = d.bands.count { it.enabled }
    val curveLabel = if (d.eq) localized("Active EQ response", "Активная АЧХ EQ") else localized("EQ bypassed; dashed curve is preview", "EQ выключен; пунктир — предпросмотр")
    val rateText = studio.pureblack.playback.rateKhz(rate) + " kHz" + if (validSourceRate == null) localized(" · preview", " · предпросмотр") else ""
    val summary = localized("Combined digital EQ response", "Суммарная цифровая АЧХ эквалайзера") + ". " + curveLabel + ". " +
        "${frequencyText(20.0)}–${frequencyText(hi)} Hz · ${signedDb(lower)}…${signedDb(upper)} dB. " +
        localized("$activeCount enabled bands. Edit bands below.", "$activeCount включённых полос. Редактирование полос ниже.")
    val editor by rememberUpdatedState(onEditBand)
    Column(verticalArrangement=Arrangement.spacedBy(4.dp)) {
        Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(8.dp)) {
            Text(curveLabel,Modifier.weight(1f),fontSize=12.sp,color=Soft,overflow=TextOverflow.Clip)
            Text(rateText,fontSize=11.sp,color=Soft)
        }
        Canvas(Modifier.fillMaxWidth().height(214.dp).background(Color(0xff101010),RoundedCornerShape(10.dp))
            .semantics { contentDescription=summary }
            .pointerInput(d.bands,rate,upper,lower) {
                detectTapGestures { point ->
                    val left=40.dp.toPx(); val right=size.width-20.dp.toPx()
                    if (right <= left) return@detectTapGestures
                    val index=d.bands.indices.minByOrNull { i ->
                        val hz=EqResponse.effectiveHz(d.bands[i],rate).coerceIn(20.0,hi)
                        abs(point.x-(left+((ln(hz/20)/ln(hi/20)).toFloat()*(right-left))))
                    } ?: return@detectTapGestures
                    val hz=EqResponse.effectiveHz(d.bands[index],rate).coerceIn(20.0,hi)
                    val x=left+(ln(hz/20)/ln(hi/20)).toFloat()*(right-left)
                    if (abs(point.x-x)<18.dp.toPx() && point.y in 4.dp.toPx()..(size.height-28.dp.toPx())) editor(index)
                }
            }) {
            val plot=Rect(40.dp.toPx(),18.dp.toPx(),size.width-20.dp.toPx(),size.height-28.dp.toPx())
            if(plot.width<=0 || plot.height<=0) return@Canvas
            fun x(hz:Double)=plot.left+(ln(hz.coerceIn(20.0,hi)/20)/ln(hi/20)).toFloat()*plot.width
            fun y(db:Double)=plot.top+((upper-db.coerceIn(lower.toDouble(),upper.toDouble()))/(upper-lower)).toFloat()*plot.height
            val paint=Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color=Soft.toArgb(); textSize=10.sp.toPx(); typeface=Typeface.create("sans-serif",Typeface.NORMAL)
            }
            fun label(text:String, atX:Float, atY:Float, align:Paint.Align) {
                paint.textAlign=align
                drawContext.canvas.nativeCanvas.drawText(text,atX,atY,paint)
            }
            label("dB",plot.left-7.dp.toPx(),plot.top-5.dp.toPx(),Paint.Align.RIGHT)
            val horizontal=(listOf(lower,0,upper)+(lower..upper step if(upper>24) 24 else 12)).distinct().sorted()
            horizontal.forEach { db ->
                val yy=y(db.toDouble()); val color=if(db==0) Muted.copy(alpha=.65f) else Line
                drawLine(color,Offset(plot.left,yy),Offset(plot.right,yy),strokeWidth=1.dp.toPx())
                label(signedDb(db),plot.left-6.dp.toPx(),yy+paint.textSize/3,Paint.Align.RIGHT)
            }
            val major=listOf(20.0,200.0,2000.0,hi).filter { it<=hi }.distinct()
            (listOf(20.0,50.0,100.0,200.0,500.0,1000.0,2000.0,5000.0,10000.0,hi).filter{it<=hi}.distinct()).forEach { f ->
                val xx=x(f)
                drawLine(Line,Offset(xx,plot.top),Offset(xx,plot.bottom),strokeWidth=1.dp.toPx())
                if(f in major) label(frequencyText(f),xx,plot.bottom+12.dp.toPx(),Paint.Align.CENTER)
            }
            label("Hz",plot.right,plot.bottom+23.dp.toPx(),Paint.Align.RIGHT)
            clipRect(plot.left,plot.top,plot.right,plot.bottom) {
                val response=Path().apply { curve.forEachIndexed { i,p-> if(i==0)moveTo(x(p.hz),y(p.db))else lineTo(x(p.hz),y(p.db)) } }
                if(d.eq) {
                    val area=Path().apply {
                        moveTo(x(curve.first().hz),y(0.0)); curve.forEach { lineTo(x(it.hz),y(it.db)) }
                        lineTo(x(curve.last().hz),y(0.0)); close()
                    }
                    drawPath(area,Paper.copy(alpha=.065f))
                    drawPath(response,Paper,style=Stroke(width=2.dp.toPx(),cap=StrokeCap.Round,join=StrokeJoin.Round))
                } else {
                    drawPath(response,Muted,style=Stroke(width=1.5.dp.toPx(),pathEffect=PathEffect.dashPathEffect(floatArrayOf(5.dp.toPx(),4.dp.toPx()))))
                    drawLine(Paper,Offset(plot.left,y(0.0)),Offset(plot.right,y(0.0)),strokeWidth=2.dp.toPx())
                }
            }
            d.bands.forEachIndexed { i,b ->
                val f=EqResponse.effectiveHz(b,rate).coerceIn(20.0,hi)
                val center=Offset(x(f),y(EqResponse.at(d.bands,rate,f)))
                drawCircle(Color(0xff101010),8.dp.toPx(),center)
                drawCircle(if(b.enabled)Paper else Muted,8.dp.toPx(),center,style=Stroke(1.dp.toPx()))
                label((i+1).toString(),center.x,center.y+paint.textSize/3,Paint.Align.CENTER)
            }
        }
        Label(if (compressedLow) localized("EQ only; response below $lower dB is clipped in the graph.","Только EQ; ниже $lower дБ кривая ограничена графиком.")
            else localized("Digital EQ only, before preamp and volume; not a headphone measurement.","Только цифровой EQ, до предусиления и громкости; не измерение наушников."),lines=3,size=11)
        if (d.bands.isNotEmpty()) Label(localized("Tap a numbered band or edit it below.","Нажми на номер полосы или измени её ниже."),size=11,lines=2)
    }
}
