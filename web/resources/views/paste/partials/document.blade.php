@use('App\View\DocumentView')
@use('App\View\Format')
@inject('languageNames', 'App\View\LanguageNames')
@php
    $docCodeUrl = null;
    foreach ($viewSwitch as $docSwitch) {
        if ($docSwitch['view'] === 'code') {
            $docCodeUrl = $docSwitch['url'];
        }
    }
    $docRenderer = new DocumentView($languageNames->resolver(), $codePrefs->wrap, $codePrefs->numbers, $docCodeUrl);
    $docTruncated = $document !== null ? $document->truncated : ($fallback !== null && $fallback->truncated);
    $docShown = $document !== null ? $document->shownLines : ($fallback !== null ? count($fallback->lines) : 0);
    $docDegraded = $document === null || $document->degraded !== null;
@endphp
@if ($docTruncated)
<x-notice type="info">{{ Format::rich('public.show.truncated', ['count' => $lineCount, 'shown' => $docShown, 'raw' => __('public.actions.raw'), 'download' => __('public.actions.download')], $lineCount) }}</x-notice>
@endif
@if ($docDegraded)
<x-notice type="info">{{ Format::rich('public.show.degraded') }}</x-notice>
@endif
@if ($document !== null)
{{ $docRenderer->render($document) }}
@elseif ($fallback !== null)
{{ $docRenderer->plain($fallback, $view, $kind ?? 'text') }}
@endif
@if ($copyText !== null)
<textarea id="paste-text" class="copy-source" hidden readonly tabindex="-1" aria-hidden="true">
{{ Format::verbatim($copyText) }}</textarea>
@endif
