@use('App\View\Format')
@use('Illuminate\Support\HtmlString')
@php
    $obs = $document->observations;
    $obsCount = static function (string $key, int $count, ?int $line): HtmlString {
        $text = e(trans_choice('public.observations.'.$key, $count, ['count' => Format::number($count)]));

        return new HtmlString($line !== null ? '<a href="#L'.$line.'">'.$text.'</a>' : $text);
    };
    $obsItems = [];
    if ($obs->bom) {
        $obsItems[] = new HtmlString(e(__('public.observations.bom')));
    }
    if ($obs->lineEndings === 'crlf' || $obs->lineEndings === 'mixed') {
        $obsItems[] = new HtmlString(e(__('public.observations.'.$obs->lineEndings)));
    }
    if ($obs->bidi > 0) {
        $obsItems[] = new HtmlString('<span class="obs-bidi">'.$obsCount('bidi', $obs->bidi, $obs->bidiLine)->toHtml().': '.e(__('public.observations.bidi_warning')).'</span>');
    }
    if ($obs->invisible > 0) {
        $obsItems[] = $obsCount('invisible', $obs->invisible, $obs->invisibleLine);
    }
    if ($obs->controls > 0) {
        $obsItems[] = $obsCount('controls', $obs->controls, $obs->controlsLine);
    }
@endphp
@if ($obsItems !== [])
<p class="meta paste-meta obs">@foreach ($obsItems as $obsItem){{ $loop->first ? '' : ' · ' }}<bdi>{{ $obsItem }}</bdi>@endforeach</p>
@endif
