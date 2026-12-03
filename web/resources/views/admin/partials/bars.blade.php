@use('App\View\Format')
@php
    $span = max(8, min(64, is_int($width ?? null) ? $width : 24));
    $lines = [];
    foreach ($rows as $row) {
        $raw = $row['value'] ?? null;
        $lines[] = [
            'label' => (string) ($row['label'] ?? ''),
            'value' => is_int($raw) ? $raw : null,
            'href' => is_string($row['href'] ?? null) ? $row['href'] : null,
            'alert' => ($row['alert'] ?? false) === true,
        ];
    }
    $peak = 0;
    foreach ($lines as $line) {
        $peak = max($peak, $line['value'] ?? 0);
    }
@endphp
<x-table :caption="$caption" class="bars">
<tbody>
@foreach ($lines as $line)
@php
    $value = $line['value'];
    $fill = $value === null || $value <= 0 || $peak <= 0 ? 0 : max(1, min($span, (int) round($value / $peak * $span)));
@endphp
<tr @class(['hot' => $line['alert'] && $fill > 0])>
<th scope="row">{{ $line['label'] }}</th>
<td class="num">@if ($value === null)<span class="meta">{{ __('admin.dashboard.unavailable') }}</span>@elseif ($line['href'] !== null)<a href="{{ $line['href'] }}"><data value="{{ $value }}">{{ Format::number($value) }}</data></a>@else<data value="{{ $value }}">{{ Format::number($value) }}</data>@endif</td>
<td class="bar" aria-hidden="true"><span class="bar-fill">{{ str_repeat('#', $fill) }}</span><span class="bar-track">{{ str_repeat('.', $span - $fill) }}</span></td>
</tr>
@endforeach
</tbody>
</x-table>
