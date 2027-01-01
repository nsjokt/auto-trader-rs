//! Table of built-in functions and variables: name | arguments | result type | Rust expression.
//! Argument = name[:type][=expression when missing]. Type = f number (default) · b · s · k (text or number constant) · a array · A array of numbers. In the expression the argument goes to {name}, and @T is state each call site has of its own (ta::T).
//! $c = &g.cx · $b = bar number. With several lines of the same name, the first whose arguments fit. Result type e = element of the array, a = type of the array received, a tuple is fff.
pub const FNS: &str = "
math.abs|number|f|({number}).abs()
math.sign|number|i|sign({number})
math.floor|number|i|({number}).floor()
math.ceil|number|i|({number}).ceil()
math.round|number|i|round({number})
math.round|number precision|f|round_to({number}, {precision})
math.round_to_mintick|number|f|to_tick({number}, g.cx.sym.mintick)
math.sqrt|number|f|sqrt({number})
math.pow|base exponent|f|({base}).powf({exponent})
math.exp|number|f|({number}).exp()
math.log|number|f|log({number})
math.log10|number|f|log10({number})
math.sin|angle|f|({angle}).sin()
math.cos|angle|f|({angle}).cos()
math.tan|angle|f|({angle}).tan()
math.asin|angle|f|({angle}).asin()
math.acos|angle|f|({angle}).acos()
math.atan|angle|f|({angle}).atan()
math.toradians|degrees|f|({degrees}).to_radians()
math.todegrees|radians|f|({radians}).to_degrees()
math.sum|source length|f|@Sum.f({source}, {length})
nz|source replacement=0.0|f|nz({source}, {replacement})
nz|source:b replacement:b=false|b|{source}
fixnan|source|f|@Fix.f({source})
int|x|i|trunc({x})
float|x|f|{x}
bool|x|b|truthy({x})
bool|x:b|b|{x}
string|x:s|s|{x}
ta.sma|source length|f|@Sma.f({source}, {length})
ta.ema|source length|f|@Ema.f({source}, {length})
ta.rma|source length|f|@Rma.f({source}, {length})
ta.wma|source length|f|@Wma.f({source}, {length})
ta.hma|source length|f|@Hma.f({source}, {length})
ta.vwma|source length|f|@Vwma.f({source}, g.cx.b.v, {length})
ta.swma|source|f|@Swma.f({source})
ta.alma|series length offset sigma floor:b=false|f|@Alma.f({series}, {length}, {offset}, {sigma}, {floor})
ta.linreg|source length offset|f|@Linreg.f({source}, {length}, {offset})
ta.stdev|source length biased:b=true|f|@Stdev.f({source}, {length}, {biased})
ta.variance|source length biased:b=true|f|@Variance.f({source}, {length}, {biased})
ta.dev|source length|f|@Dev.f({source}, {length})
ta.cci|source length|f|@Cci.f({source}, {length})
ta.highest|length|f|@Ext.f(g.cx.b.h, {length}, 1.0, $b)
ta.highest|source length|f|@Ext.f({source}, {length}, 1.0, $b)
ta.lowest|length|f|@Ext.f(g.cx.b.l, {length}, -1.0, $b)
ta.lowest|source length|f|@Ext.f({source}, {length}, -1.0, $b)
ta.highestbars|length|i|@Ext.bars(g.cx.b.h, {length}, 1.0, $b)
ta.highestbars|source length|i|@Ext.bars({source}, {length}, 1.0, $b)
ta.lowestbars|length|i|@Ext.bars(g.cx.b.l, {length}, -1.0, $b)
ta.lowestbars|source length|i|@Ext.bars({source}, {length}, -1.0, $b)
ta.pivothigh|leftbars rightbars|f|@Pivot.f(g.cx.b.h, {leftbars}, {rightbars}, 1.0)
ta.pivothigh|source leftbars rightbars|f|@Pivot.f({source}, {leftbars}, {rightbars}, 1.0)
ta.pivotlow|leftbars rightbars|f|@Pivot.f(g.cx.b.l, {leftbars}, {rightbars}, -1.0)
ta.pivotlow|source leftbars rightbars|f|@Pivot.f({source}, {leftbars}, {rightbars}, -1.0)
ta.change|source length=1.0|f|@Change.f({source}, {length})
ta.change|source:b length=1.0|b|@Change.flag({source}, {length})
ta.mom|source length|f|@Change.f({source}, {length})
ta.roc|source length|f|@Change.roc({source}, {length})
ta.crossover|source1 source2|b|@Cross.over({source1}, {source2})
ta.crossunder|source1 source2|b|@Cross.under({source1}, {source2})
ta.cross|source1 source2|b|@Cross.any({source1}, {source2})
ta.barssince|condition:b|i|@Since.f({condition})
ta.valuewhen|condition:b source occurrence|f|@When<f64>.f({condition}, {source}, {occurrence})
ta.valuewhen|condition:b source:b occurrence|b|@When<bool>.f({condition}, {source}, {occurrence})
ta.rising|source length|b|@Mono.f({source}, {length}, 1.0)
ta.falling|source length|b|@Mono.f({source}, {length}, -1.0)
ta.cum|source|f|@Cum.f({source})
ta.max|source|f|@Peak.f({source}, 1.0)
ta.min|source|f|@Peak.f({source}, -1.0)
ta.range|source length|f|(@Ext.f({source}, {length}, 1.0, $b) - @Ext.f({source}, {length}, -1.0, $b))
ta.tr|handle_na:b=false|f|ta::tr($c, {handle_na})
ta.atr|length|f|@Atr.f($c, {length})
ta.rsi|source length|f|@Rsi.f({source}, {length})
ta.mfi|series length|f|@Mfi.f({series}, g.cx.b.v, {length})
ta.cmo|series length|f|@Cmo.f({series}, {length})
ta.stoch|source high low length|f|@Stoch.f({source}, {high}, {low}, {length}, $b)
ta.wpr|length|f|@Wpr.f($c, {length})
ta.macd|source fastlen slowlen siglen|fff|@Macd.f({source}, {fastlen}, {slowlen}, {siglen})
ta.tsi|source short_length long_length|f|@Tsi.f({source}, {short_length}, {long_length})
ta.cog|source length|f|@Cog.f({source}, {length})
ta.bb|series length mult|fff|@Bb.f({series}, {length}, {mult})
ta.bbw|series length mult|f|@Bb.width({series}, {length}, {mult})
ta.kc|series length mult useTrueRange:b=true|fff|@Kc.f($c, {series}, {length}, {mult}, {useTrueRange})
ta.kcw|series length mult useTrueRange:b=true|f|@Kc.width($c, {series}, {length}, {mult}, {useTrueRange})
ta.dmi|diLength adxSmoothing|fff|@Dmi.f($c, {diLength}, {adxSmoothing})
ta.supertrend|factor atrPeriod|ff|@Supertrend.f($c, {factor}, {atrPeriod})
ta.sar|start inc max|f|@Sar.f($c, {start}, {inc}, {max})
ta.correlation|source1 source2 length|f|@Corr.f({source1}, {source2}, {length})
ta.percentrank|source length|f|@Rank.percent({source}, {length})
ta.percentile_linear_interpolation|source length percentage|f|@Rank.linear({source}, {length}, {percentage})
ta.percentile_nearest_rank|source length percentage|f|@Rank.nearest({source}, {length}, {percentage})
ta.median|source length|f|@Rank.median({source}, {length})
ta.mode|source length|f|@Rank.mode({source}, {length})
ta.vwap|source|f|@Vwap.day($c, {source})
ta.vwap|source anchor:b|f|@Vwap.f($c, {source}, {anchor})
str.tostring|value:s|s|{value}
str.tostring|value|s|num_str({value})
str.tostring|value:b|s|(if {value} { \"true\" } else { \"false\" })
str.tostring|value format:k|s|num_fmt({value}, {format})
str.tonumber|string:s|f|to_num({string})
str.length|string:s|i|({string}.chars().count() as f64)
str.contains|source:s str:s|b|{source}.contains({str})
str.startswith|source:s str:s|b|{source}.starts_with({str})
str.endswith|source:s str:s|b|{source}.ends_with({str})
str.pos|source:s str:s|i|{source}.find({str}).map_or(NAN, |k| {source}[..k].chars().count() as f64)
str.lower|source:s|s|intern(&{source}.to_lowercase())
str.upper|source:s|s|intern(&{source}.to_uppercase())
str.trim|source:s|s|intern({source}.trim())
str.substring|source:s begin_pos end_pos=NAN|s|substring({source}, {begin_pos}, {end_pos})
str.replace_all|source:s target:s replacement:s|s|intern(&{source}.replace({target}, {replacement}))
str.repeat|source:s repeat|s|intern(&{source}.repeat({repeat} as usize))
str.split|string:s separator:s|S|split({string}, {separator})
array.size|id:a|i|{id}.size()
array.get|id:a index|e|{id}.get({index}, $6)
array.first|id:a|e|{id}.first()
array.last|id:a|e|{id}.last()
array.pop|id:a|e!|{id}.pop()
array.shift|id:a|e!|{id}.shift()
array.remove|id:a index|e!|{id}.remove({index}, $6)
array.set|id:a index value:e|v!|{id}.set({index}, {value}, $6)
array.push|id:a value:e|v!|{id}.push({value})
array.unshift|id:a value:e|v!|{id}.unshift({value})
array.insert|id:a index value:e|v!|{id}.insert({index}, {value}, $6)
array.fill|id:a value:e index_from=0.0 index_to=NAN|v!|{id}.fill({value}, {index_from}, {index_to})
array.clear|id:a|v!|{id}.clear()
array.reverse|id:a|v!|{id}.reverse()
array.concat|id:a id2:a|a!|{id}.concat(&{id2})
array.copy|id:a|a|{id}.copy()
array.slice|id:a index_from index_to|a~|{id}.slice({index_from}, {index_to})
array.indexof|id:a value:e|i|{id}.indexof(&{value})
array.lastindexof|id:a value:e|i|{id}.lastindexof(&{value})
array.includes|id:a value:e|b|{id}.includes(&{value})
array.sum|id:A|f|{id}.sum()
array.avg|id:A|f|{id}.avg()
array.min|id:A nth=0.0|f|{id}.min({nth})
array.max|id:A nth=0.0|f|{id}.max({nth})
array.range|id:A|f|{id}.range()
array.median|id:A|f|{id}.median()
array.stdev|id:A biased:b=true|f|{id}.stdev({biased})
array.variance|id:A biased:b=true|f|{id}.variance({biased})
array.sort|id:A order:b=false|v!|{id}.sort({order})
array.sort_indices|id:A order:b=false|a|{id}.sort_indices({order})
array.percentile_linear_interpolation|id:A percentage|f|{id}.percentile_linear({percentage})
array.percentile_nearest_rank|id:A percentage|f|{id}.percentile_nearest({percentage})
array.every|id:B|b|{id}.every()
array.some|id:B|b|{id}.some()
array.join|id:S separator:s|s|{id}.join({separator})
time|timeframe:s session:s=\"\" timezone:s=\"\"|i|time_in($c, {timeframe}, {session}, {timezone})
time_close|timeframe:s session:s=\"\" timezone:s=\"\"|i|time_close_in($c, {timeframe}, {session}, {timezone})
timestamp|dateString:k|i|DATE
timestamp|year month day hour=0.0 minute=0.0 second=0.0|i|timestamp(g.cx.sym.tz, {year}, {month}, {day}, {hour}, {minute}, {second})
timestamp|timezone:s year month day hour=0.0 minute=0.0 second=0.0|i|timestamp({timezone}, {year}, {month}, {day}, {hour}, {minute}, {second})
year|time timezone:s=g.cx.sym.tz|i|parts({time}, {timezone})[0]
month|time timezone:s=g.cx.sym.tz|i|parts({time}, {timezone})[1]
dayofmonth|time timezone:s=g.cx.sym.tz|i|parts({time}, {timezone})[2]
hour|time timezone:s=g.cx.sym.tz|i|parts({time}, {timezone})[3]
minute|time timezone:s=g.cx.sym.tz|i|parts({time}, {timezone})[4]
second|time timezone:s=g.cx.sym.tz|i|parts({time}, {timezone})[5]
dayofweek|time timezone:s=g.cx.sym.tz|i|parts({time}, {timezone})[6]
timeframe.in_seconds|timeframe:s=g.cx.tf|i|tf_secs(if {timeframe}.is_empty() { g.cx.tf } else { {timeframe} })
timeframe.change|timeframe:s|b|tf_change($c, {timeframe})
strategy.closedtrades.profit|trade_num|f|g.bk.trade(false, {trade_num}, |t| t.profit)
strategy.closedtrades.entry_price|trade_num|f|g.bk.trade(false, {trade_num}, |t| t.entry)
strategy.closedtrades.exit_price|trade_num|f|g.bk.trade(false, {trade_num}, |t| t.exit)
strategy.closedtrades.entry_bar_index|trade_num|i|g.bk.trade(false, {trade_num}, |t| t.entry_bar)
strategy.closedtrades.exit_bar_index|trade_num|i|g.bk.trade(false, {trade_num}, |t| t.exit_bar)
strategy.closedtrades.entry_time|trade_num|i|g.bk.trade(false, {trade_num}, |t| t.entry_t)
strategy.closedtrades.exit_time|trade_num|i|g.bk.trade(false, {trade_num}, |t| t.exit_t)
strategy.closedtrades.size|trade_num|f|g.bk.trade(false, {trade_num}, |t| t.qty * t.dir)
strategy.closedtrades.commission|trade_num|f|g.bk.trade(false, {trade_num}, |t| t.fee)
strategy.closedtrades.entry_id|trade_num|s|g.bk.trade_s(false, {trade_num}, |t| t.id)
strategy.opentrades.entry_price|trade_num|f|g.bk.trade(true, {trade_num}, |t| t.entry)
strategy.opentrades.entry_bar_index|trade_num|i|g.bk.trade(true, {trade_num}, |t| t.entry_bar)
strategy.opentrades.entry_time|trade_num|i|g.bk.trade(true, {trade_num}, |t| t.entry_t)
strategy.opentrades.size|trade_num|f|g.bk.trade(true, {trade_num}, |t| t.qty * t.dir)
strategy.opentrades.entry_id|trade_num|s|g.bk.trade_s(true, {trade_num}, |t| t.id)
strategy.opentrades.profit|trade_num|f|g.bk.trade(true, {trade_num}, |t| g.bk.profit_open(t))
strategy.default_entry_qty|fill_price|f|g.bk.default_entry_qty({fill_price})
";

/// Orders — where decisions end. Description and alert arguments are dropped (COMMENT). `when` only up to v5.
pub const ORDERS: &str = "
strategy.entry|id:s direction:b qty=NAN limit=NAN stop=NAN oca_name:s=\"\" oca_type=0.0 comment:c alert_message:c disable_alert:c|entry({id}, {direction}, {qty}, {limit}, {stop}, {oca_name}, {oca_type})
strategy.order|id:s direction:b qty=NAN limit=NAN stop=NAN oca_name:s=\"\" oca_type=0.0 comment:c alert_message:c disable_alert:c|order({id}, {direction}, {qty}, {limit}, {stop}, {oca_name}, {oca_type})
strategy.exit|id:s from_entry:s=\"\" qty=NAN qty_percent=NAN profit=NAN limit=NAN loss=NAN stop=NAN trail_price=NAN trail_points=NAN trail_offset=NAN oca_name:c comment:c|exit({id}, {from_entry}, {qty}, {qty_percent}, [{profit}, {limit}, {loss}, {stop}], [{trail_price}, {trail_points}, {trail_offset}])
strategy.close|id:s comment:c qty=NAN qty_percent=NAN alert_message:c immediately:b=false|close({id}, {qty}, {qty_percent}, {immediately}, $n)
strategy.close_all|comment:c alert_message:c immediately:b=false|close_all({immediately}, $n)
strategy.cancel|id:s|cancel({id})
strategy.cancel_all||cancel_all()
strategy.risk.allow_entry_in|value:s|allow_only({value})
";
pub const COMMENT: [&str; 13] = ["comment", "alert_message", "disable_alert", "comment_profit", "comment_loss", "comment_trailing", "alert_profit", "alert_loss", "alert_trailing", "oca_name", "when", "alert", "freq"];

/// name = type | Rust expression | expression for k bars ago (without one, the value is stored bar by bar).
pub const VARS: &str = "
open=f|g.cx.b.o|g.cx.at({k}).o
high=f|g.cx.b.h|g.cx.at({k}).h
low=f|g.cx.b.l|g.cx.at({k}).l
close=f|g.cx.b.c|g.cx.at({k}).c
volume=f|g.cx.b.v|g.cx.at({k}).v
time=i|g.cx.b.t|g.cx.at({k}).t
hl2=f|g.cx.b.hl2()|g.cx.at({k}).hl2()
hlc3=f|g.cx.b.hlc3()|g.cx.at({k}).hlc3()
ohlc4=f|g.cx.b.ohlc4()|g.cx.at({k}).ohlc4()
hlcc4=f|g.cx.b.hlcc4()|g.cx.at({k}).hlcc4()
bar_index=i|g.cx.bar_index|g.cx.index({k})
time_close=i|g.cx.end()|
time_tradingday=i|tf_start(g.cx.b.t, \"1D\")|
ta.tr=f|ta::tr(&g.cx, false)|ta::tr_at(&g.cx, {k})
year=i|parts(g.cx.b.t, g.cx.sym.tz)[0]|
month=i|parts(g.cx.b.t, g.cx.sym.tz)[1]|
dayofmonth=i|parts(g.cx.b.t, g.cx.sym.tz)[2]|
hour=i|parts(g.cx.b.t, g.cx.sym.tz)[3]|
minute=i|parts(g.cx.b.t, g.cx.sym.tz)[4]|
second=i|parts(g.cx.b.t, g.cx.sym.tz)[5]|
dayofweek=i|parts(g.cx.b.t, g.cx.sym.tz)[6]|
dayofweek.sunday=i|1.0|
dayofweek.monday=i|2.0|
dayofweek.tuesday=i|3.0|
dayofweek.wednesday=i|4.0|
dayofweek.thursday=i|5.0|
dayofweek.friday=i|6.0|
dayofweek.saturday=i|7.0|
math.pi=f|std::f64::consts::PI|
math.e=f|std::f64::consts::E|
math.phi=f|1.618033988749895|
math.rphi=f|0.6180339887498948|
barstate.isfirst=b|(g.cx.bar_index == 0.0)|
barstate.isconfirmed=b|true|
barstate.ishistory=b|true|
barstate.isrealtime=b|false|
barstate.isnew=b|true|
syminfo.tickerid=s|g.cx.sym.id()|
syminfo.ticker=s|g.cx.sym.ticker|
syminfo.root=s|g.cx.sym.ticker|
syminfo.prefix=s|g.cx.sym.prefix|
syminfo.timezone=s|g.cx.sym.tz|
syminfo.type=s|g.cx.sym.kind|
syminfo.currency=s|g.cx.sym.currency|
syminfo.basecurrency=s|g.cx.sym.base|
syminfo.session=s|\"24x7\"|
syminfo.mintick=f|g.cx.sym.mintick|
syminfo.pointvalue=f|g.cx.sym.point|
syminfo.mincontract=f|g.cx.sym.lot|
timeframe.period=s|g.cx.tf|
timeframe.main_period=s|g.cx.tf|
timeframe.multiplier=i|tf_split(g.cx.tf).0|
timeframe.isintraday=b|\"mS\".contains(tf_split(g.cx.tf).1)|
timeframe.isminutes=b|(tf_split(g.cx.tf).1 == 'm')|
timeframe.isseconds=b|(tf_split(g.cx.tf).1 == 'S')|
timeframe.isdaily=b|(tf_split(g.cx.tf).1 == 'D')|
timeframe.isweekly=b|(tf_split(g.cx.tf).1 == 'W')|
timeframe.ismonthly=b|(tf_split(g.cx.tf).1 == 'M')|
timeframe.isdwm=b|\"DWM\".contains(tf_split(g.cx.tf).1)|
order.ascending=b|false|
order.descending=b|true|
strategy.long=b|true|
strategy.short=b|false|
strategy.direction.long=s|\"long\"|
strategy.direction.short=s|\"short\"|
strategy.direction.all=s|\"all\"|
strategy.oca.none=f|0.0|
strategy.oca.cancel=f|1.0|
strategy.oca.reduce=f|2.0|
strategy.fixed=s|\"fixed\"|
strategy.cash=s|\"cash\"|
strategy.percent_of_equity=s|\"equity\"|
strategy.commission.percent=s|\"percent\"|
strategy.commission.cash_per_contract=s|\"contract\"|
strategy.commission.cash_per_order=s|\"order\"|
strategy.position_size=f|g.bk.size()|
strategy.position_avg_price=f|g.bk.avg()|
strategy.position_entry_name=s|g.bk.entry_name()|
strategy.equity=f|g.bk.equity()|
strategy.initial_capital=f|g.bk.c.capital|
strategy.netprofit=f|g.bk.net|
strategy.netprofit_percent=f|(g.bk.net / g.bk.c.capital * 100.0)|
strategy.openprofit=f|g.bk.open_profit()|
strategy.openprofit_percent=f|(g.bk.open_profit() / (g.bk.c.capital + g.bk.net) * 100.0)|
strategy.grossprofit=f|g.bk.gross[0]|
strategy.grossloss=f|(g.bk.gross[1] + g.bk.paid())|
strategy.closedtrades=i|(g.bk.closed.len() as f64)|
strategy.opentrades=i|(g.bk.open.len() as f64)|
strategy.wintrades=i|g.bk.count[0]|
strategy.losstrades=i|g.bk.count[1]|
strategy.eventrades=i|g.bk.count[2]|
ta.vwap=f|@Vwap.day(&g.cx, g.cx.b.hlc3())|
ta.obv=f|@Obv.f(&g.cx)|
";

/// Names used for the screen only — dropped. When their value flows into a decision, the conversion is refused.
pub const DRAW_NS: [&str; 24] = ["label", "line", "box", "table", "linefill", "polyline", "color", "plot", "shape", "size", "location", "text", "xloc", "yloc", "extend", "position", "format", "font", "hline", "display", "scale", "log", "chart", "alert"];
pub const DRAW_FN: [&str; 16] = ["plotcandle", "plotbar", "hline", "fill", "bgcolor", "barcolor", "alert", "color", "label", "line", "box", "table", "linefill", "polyline", "plotarrow", "max_bars_back"];
pub const PLOTS: [&str; 4] = ["plot", "plotshape", "plotchar", "alertcondition"];
pub const SCALARS: [&str; 5] = ["int", "float", "bool", "string", "color"];
/// What is known to exist but is not converted, with the reason.
/// Does array.<m> change its array (result type marked `!` above).
pub fn changes(m: &str) -> bool { FNS.lines().any(|l| { let mut c = l.split('|'); c.next().and_then(|n| n.strip_prefix("array.")) == Some(m) && c.nth(1).is_some_and(|t| t.ends_with('!')) }) }
/// Is strategy.<m> (or strategy.risk.<m>) an order.
pub fn orders(m: &str) -> bool { ORDERS.lines().any(|l| l.split('|').next().and_then(|n| n.rsplit('.').next()) == Some(m)) }
pub fn known_unsupported(n: &str) -> Option<&'static str> {
    Some(match n {
        "barstate.islast" | "barstate.islastconfirmedhistory" | "last_bar_index" | "last_bar_time" | "timenow" => "a value that knows the last bar or the present time in advance",
        "request.security_lower_tf" => "a timeframe shorter than the chart's",
        "request.financial" | "request.earnings" | "request.dividends" | "request.splits" | "request.economic" | "request.quandl" | "request.seed" | "request.currency_rate" | "request.footprint" => "outside data other than bars",
        "bid" | "ask" => "order book",
        "math.random" => "random numbers",
        "strategy.convert_to_account" | "strategy.convert_to_symbol" | "strategy.account_currency" => "conversion of the account currency",
        "strategy.max_drawdown" | "strategy.max_drawdown_percent" | "strategy.max_runup" | "strategy.max_runup_percent" | "strategy.margin_liquidation_price" | "strategy.avg_trade" | "strategy.avg_winning_trade" | "strategy.avg_losing_trade" | "strategy.avg_trade_percent" | "strategy.avg_winning_trade_percent" | "strategy.avg_losing_trade_percent" | "strategy.grossprofit_percent" | "strategy.grossloss_percent" | "strategy.max_contracts_held_all" | "strategy.max_contracts_held_long" | "strategy.max_contracts_held_short" => "performance statistics",
        "str.format" | "str.format_time" | "str.replace" | "str.match" => "text formatting",
        "ta.rci" | "ta.pivot_point_levels" | "ta.accdist" | "ta.iii" | "ta.nvi" | "ta.pvi" | "ta.pvt" | "ta.wad" | "ta.wvad" => "an indicator that is not ported yet",
        _ if n.starts_with("matrix.") => "matrices",
        _ if n.starts_with("ticker.") => "altered bars (Heikin Ashi and the like) or combined symbols",
        _ if n.starts_with("strategy.risk.") => "account risk limits (strategy.risk)",
        _ if n.starts_with("strategy.closedtrades.") || n.starts_with("strategy.opentrades.") => "statistics of single trades",
        _ if n.starts_with("array.") => "an array function that is not ported yet",
        _ if n.starts_with("session.") || n.starts_with("syminfo.") => "exchange session or symbol information",
        _ => return None,
    })
}
