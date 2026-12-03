@use('App\View\ScrollBox')
@props(['caption' => null, 'fixed' => false, 'rows' => 0, 'scroll' => false])
<div @class(['table-wrap', 'fixed' => $fixed === true])@if ($scroll === true){{ ScrollBox::attrs() }}@endif>
<table {{ $attributes->class(['sticky' => $rows > 20]) }}>
@if ($caption !== null)
<caption class="sr-only">{{ $caption }}</caption>
@endif
{{ $slot }}
</table>
</div>
