@props(['text', 'items' => []])
<div class="notice notice-error error-summary" id="form-errors" role="alert" tabindex="-1">
<p>[!] {{ $text }}</p>
@if ($items !== [])
<ul>
@foreach ($items as $item)
<li><a href="#{{ $item['field'] }}">{{ $item['message'] }}</a></li>
@endforeach
</ul>
@endif
</div>
