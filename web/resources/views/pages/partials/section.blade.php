<h3>{{ $section['title'] }}</h3>
@foreach ($section['paragraphs'] ?? [] as $paragraph)
<p>{{ $paragraph }}</p>
@endforeach
@php
    $sectionItems = ($section['list'] ?? null) === 'rules' ? (__('public.rules.sections')[0]['items'] ?? []) : ($section['items'] ?? []);
@endphp
@if ($sectionItems !== [])
<ul>
@foreach ($sectionItems as $item)
<li>{{ $item }}</li>
@endforeach
</ul>
@endif
@if (($section['list'] ?? null) === 'rules')
<p><a href="{{ url('/rules') }}">[&nbsp;{{ __('public.report.rules_link') }}&nbsp;]</a></p>
@endif
