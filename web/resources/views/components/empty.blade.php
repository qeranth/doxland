@props(['text', 'action' => null])
<div {{ $attributes->class(['empty-box']) }}>
<p>{{ $text }}</p>
@if (is_array($action) && is_string($action['url'] ?? null) && is_string($action['label'] ?? null))
<p><a href="{{ $action['url'] }}">[&nbsp;{{ $action['label'] }}&nbsp;]</a></p>
@endif
</div>
