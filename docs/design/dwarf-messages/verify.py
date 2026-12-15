"""Headless interaction checks and 2x captures, all from file:// with no server."""
import argparse
import json
import os
import time
from pathlib import Path
from urllib.parse import urlencode
from playwright.sync_api import sync_playwright, expect

HERE = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument('--shots-only', action='store_true')
args = parser.parse_args()
errors, network, checks = [], [], []

def url(**kw):
    return (HERE / 'mockups.html').as_uri() + '#' + urlencode(kw)

def go(page, **kw):
    page.goto('about:blank')
    page.goto(url(**kw))
    page.evaluate('document.fonts.ready')
    page.mouse.move(0,0)

def act(page, action, id=None):
    selector = f'[data-action="{action}"]' + (f'[data-id="{id}"]' if id is not None else '')
    page.locator(selector).first.click()

def overflow(page):
    assert page.evaluate('document.documentElement.scrollWidth <= innerWidth'), 'Horizontal viewport overflow'
    assert page.evaluate('document.documentElement.scrollHeight <= innerHeight'), 'Vertical viewport overflow'
    assert page.locator('.pane').evaluate('(p)=>p.scrollWidth<=p.clientWidth'), 'Pane overflow'

def reply_alignment(box):
    edges=box.evaluate("""box=>{
        const field=box.querySelector('textarea'),style=getComputedStyle(field);
        const message=box.parentElement.querySelector(':scope>.message:not(.own)');
        const clip=box.querySelector('[data-action=attach]'),send=box.querySelector('[data-action=send]');
        return {text:field.getBoundingClientRect().left+parseFloat(style.borderLeftWidth)+parseFloat(style.paddingLeft),
            message:message.getBoundingClientRect().left,box:box.getBoundingClientRect().left,
            fieldRight:field.getBoundingClientRect().right,clipLeft:clip.getBoundingClientRect().left,
            clipRight:clip.getBoundingClientRect().right,sendLeft:send.getBoundingClientRect().left,
            order:[...box.querySelector('.compose-row').children].map(el=>el.tagName==='TEXTAREA'?'text':el.dataset.action)};
    }""")
    assert abs(edges['text']-edges['message'])<0.01, edges
    assert edges['box']<edges['message'], edges
    assert edges['fieldRight']<edges['clipLeft']<edges['clipRight']<edges['sendLeft'], edges
    assert edges['order']==['text','attach','send'], edges

def wait_model(page, expression, timeout=7000):
    end=time.monotonic()+timeout/1000
    while not page.evaluate(expression):
        assert time.monotonic()<end, expression
        page.wait_for_timeout(50)

def open_round(page, design):
    if design == 'a': act(page, 'thread', 'round')
    if design == 'b':
        act(page, 'reply', 'round')
        expect(page.locator('textarea[data-draft=round]')).to_be_focused()

with sync_playwright() as pw:
    launch = {'headless': True}
    if os.environ.get('PLAYWRIGHT_CHROMIUM_EXECUTABLE'):
        launch['executable_path'] = os.environ['PLAYWRIGHT_CHROMIUM_EXECUTABLE']
    browser = pw.chromium.launch(**launch)
    context = browser.new_context(viewport={'width':1440,'height':900},device_scale_factor=2)
    page = context.new_page()
    page.clock.install()
    page.on('pageerror', lambda error: errors.append(str(error)))
    page.on('console', lambda message: errors.append(message.text) if message.type in ['error','warning'] else None)
    page.on('request', lambda request: network.append(request.url) if request.url.startswith(('http:', 'https:')) else None)
    if not args.shots_only:
        for theme in ['dark','light']:
            for width,height in [(1440,900),(390,844)]:
                page.set_viewport_size({'width':width,'height':height})
                go(page,design='c',dwarf='dvalin',theme=theme)
                act(page,'expand','refund');act(page,'expand','preview')
                for id in ['round','login','refund','preview']:
                    box=page.locator(f'[data-compose={id}]')
                    field=box.locator('textarea')
                    box.scroll_into_view_if_needed();field.evaluate('el=>el.blur()');page.mouse.move(0,0)
                    before=box.bounding_box()
                    reply_alignment(box)
                    box.hover();reply_alignment(box)
                    assert box.bounding_box()==before
                    field.click();reply_alignment(box)
                    assert box.bounding_box()==before
                    field.fill('Aligned reply');reply_alignment(box)
                    assert box.bounding_box()==before
                    field.fill('');field.evaluate('el=>el.blur()')
                # The bottom composer retains its left paperclip and normal inset.
                bottom=page.locator('.bottom-write .compose-row')
                assert bottom.evaluate("e=>[...e.children].map(c=>c.tagName==='TEXTAREA'?'text':c.dataset.action)")==['attach','text','send']
                overflow(page)
                checks.append(f'C {theme} {width}px: card and expanded-thread reply text aligned at rest/hover/focus/typing, right-side tools, unchanged bottom field')
                print(checks[-1],flush=True)
        # C: quiet fields, real card-level picture paste/drop, and visit-scoped rows.
        for width,height in [(1440,900),(390,844)]:
            page.set_viewport_size({'width':width,'height':height})
            go(page,design='c',dwarf='dvalin',theme='dark')
            refund=page.locator('#card-refund')
            expect(refund).to_have_class('thread-row with-row')
            expect(refund.locator('.preview')).to_have_text('The discount is missing from the total. Fixing it now.')
            assert refund.locator('time').inner_text()=='15:33'
            assert page.locator('[data-compose=refund]').count()==0
            refund.focus();refund.press('Enter')
            assert page.locator('#card-refund .message').count()==3
            assert page.locator('[data-compose=refund]').is_visible()
            if width==1440: page.locator('[data-action=dwarf][data-value=orrin]').click()
            else: page.locator('#dwarf-picker').select_option('orrin')
            if width==1440: page.locator('[data-action=dwarf][data-value=dvalin]').click()
            else: page.locator('#dwarf-picker').select_option('dvalin')
            assert page.locator('[data-compose=refund]').count()==0
            page.locator('#card-refund').click()
            assert page.locator('[data-compose=refund]').count()==1
            box=page.locator('[data-compose=round]')
            field=box.locator('textarea')
            box.scroll_into_view_if_needed();page.mouse.move(0,0)
            assert field.get_attribute('placeholder')=='Reply…'
            assert box.evaluate("e=>getComputedStyle(e).borderTopColor")=='rgba(0, 0, 0, 0)'
            assert box.locator('[data-action=attach]').evaluate('e=>getComputedStyle(e).opacity')=='0'
            before=box.bounding_box()
            box.hover()
            assert box.locator('[data-action=attach]').evaluate('e=>getComputedStyle(e).opacity')=='1'
            assert box.bounding_box()==before
            field.click()
            assert box.locator('[data-action=send]').evaluate('e=>getComputedStyle(e).opacity')=='0.42'
            assert box.bounding_box()==before
            field.fill('A short reply');page.locator('#card-round').focus();page.mouse.move(0,0)
            assert box.locator('[data-action=attach]').evaluate('e=>getComputedStyle(e).opacity')=='1'
            assert box.bounding_box()==before
            field.fill('');page.locator('#card-round').focus();page.mouse.move(0,0)
            assert box.locator('[data-action=attach]').evaluate('e=>getComputedStyle(e).opacity')=='0'
            for event in ['paste','drop']:
                page.locator('#card-round').evaluate("""(el,event)=>{const bytes=Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aA1cAAAAASUVORK5CYII='),c=>c.charCodeAt(0));const dt=new DataTransfer();dt.items.add(new File([bytes],'refund-receipt.png',{type:'image/png'}));el.dispatchEvent(event==='paste'?new ClipboardEvent(event,{clipboardData:dt,bubbles:true,cancelable:true}):new DragEvent(event,{dataTransfer:dt,bubbles:true,cancelable:true}));}""",event)
                expect(box.locator('.attachment')).to_have_count(1)
                page.locator('#card-round').focus();page.mouse.move(0,0)
                assert box.locator('[data-action=attach]').evaluate('e=>getComputedStyle(e).opacity')=='1'
                act(page,'remove-file','round')
            act(page,'option','round')
            assert page.locator('[data-compose=round]').count()==1
            assert 'Dvalin reads it at the next step' in page.locator('#card-round').inner_text()
            assert page.locator('.now-status time').inner_text()=='16:12 · just now'
            assert '0 min ago' not in page.locator('.pane').inner_text()
            assert 'Tax module nearly done. Two things need you.' in ' '.join(page.locator('.history-status').all_inner_texts())
            page.clock.fast_forward(5100)
            wait_model(page,"model.dvalin.threads[0].messages.at(-1).who==='dwarf'")
            assert 'Per order it is.' in page.locator('#card-round').inner_text()
            if width==1440:
                page.locator('[data-action=dwarf][data-value=orrin]').click()
                page.locator('[data-action=dwarf][data-value=dvalin]').click()
            else:
                page.locator('#dwarf-picker').select_option('orrin')
                page.locator('#dwarf-picker').select_option('dvalin')
            assert page.locator('[data-compose=round]').count()==0
            expect(page.locator('#card-round')).to_have_class('thread-row with-row')
            assert page.locator('#card-login.card.waiting').count()==1
            checks.append(f'C {width}px: compact rows, click/Enter expand, answer stays open until leaving, quiet field geometry, card picture paste/drop, just now')
            print(checks[-1],flush=True)
        # True touch has no hover: tapping the quiet line reveals the controls.
        touch_context=browser.new_context(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
        touch=touch_context.new_page()
        touch.on('pageerror',lambda error: errors.append(str(error)))
        touch.on('console',lambda message: errors.append(message.text) if message.type in ['error','warning'] else None)
        touch.on('request',lambda request: network.append(request.url) if request.url.startswith(('http:', 'https:')) else None)
        go(touch,design='c',dwarf='dvalin',theme='dark')
        touch_field=touch.locator('[data-compose=round] textarea')
        touch_field.scroll_into_view_if_needed()
        touch_box=touch.locator('[data-compose=round]')
        assert touch_box.locator('[data-action=attach]').evaluate('e=>getComputedStyle(e).opacity')=='0'
        size_before=touch_box.bounding_box()
        reply_alignment(touch_box)
        touch_field.tap()
        expect(touch_field).to_be_focused()
        assert touch_box.locator('[data-action=attach]').evaluate('e=>getComputedStyle(e).opacity')=='1'
        assert touch_box.bounding_box()==size_before
        reply_alignment(touch_box)
        touch_context.close()
        checks.append('C touch: tapping quiet reply reveals the field without changing its size')
        # Unread dots reflect arrivals while away, never outstanding action counts.
        for design in 'abc':
            page.set_viewport_size({'width':1440,'height':900})
            go(page,design=design,dwarf='dvalin',theme='dark')
            assert page.locator('[data-count=tab]').count()==0
            assert page.locator('[data-unread=tab]').count()==0
            assert page.locator('[data-action=tab][data-value=messages]').inner_text()=='Messages'
            assert page.locator('textarea[data-draft=""]').get_attribute('placeholder')=='New message to Dvalin…'
            assert 'New thread' not in page.locator('.pane').inner_text()
            open_round(page,design);act(page,'option','round')
            page.locator('[data-action=tab][data-value=chat]').click()
            page.clock.fast_forward(5100)
            expect(page.locator('[data-unread=tab]')).to_have_count(1)
            assert page.locator('[data-unread=tab]').inner_text()==''
            assert page.locator('[data-action=needs]').inner_text()=='1 need you'
            assert page.locator('[data-count=sidebar]').inner_text()=='1'
            page.locator('[data-action=tab][data-value=messages]').click()
            assert page.locator('[data-unread=tab]').count()==0
            assert page.evaluate('model.dvalin.statuses[0][1]')=='Tax module nearly done. One thing needs you.'
            if design=='a': act(page,'back')
            field=page.locator('textarea[data-draft=""]')
            field.fill('Another check');field.press('Enter')
            page.locator('[data-action=dwarf][data-value=orrin]').click()
            page.clock.fast_forward(5100)
            assert page.evaluate('model.dvalin.unread') is True
            assert page.locator('[data-unread=tab]').count()==0
            page.locator('[data-action=tab][data-value=chat]').click()
            page.locator('[data-action=dwarf][data-value=dvalin]').click()
            assert page.locator('[data-unread=tab]').count()==1
            page.locator('[data-action=tab][data-value=messages]').click()
            assert page.locator('[data-unread=tab]').count()==0
            assert page.evaluate('model.dvalin.unread') is False
            checks.append(f'{design.upper()}: unread dot on arrivals in another tab/dwarf, cleared on Messages, needs counts independent, new-message placeholder')
            print(checks[-1],flush=True)
        for design in 'abc':
            for theme in ['dark', 'light']:
                for width,height in [(1440,900),(390,844)]:
                    page.set_viewport_size({'width':width,'height':height})
                    go(page,design=design,dwarf='dvalin',theme=theme)
                    overflow(page)
                    assert page.locator('[data-unread=tab]').count()==0
                    assert page.locator('[data-count=sidebar]').inner_text()=='2'
                    assert page.locator('[data-action=needs]').inner_text()=='2 need you'
                    open_round(page,design)
                    card=page.locator('[data-card=round]').first
                    card.focus()
                    page.keyboard.press('1')
                    assert page.locator('[data-unread=tab]').count()==0
                    assert page.locator('[data-count=sidebar]').inner_text()=='1'
                    if design=='a': assert page.locator('.next').is_visible()
                    page.clock.fast_forward(5100)
                    wait_model(page,"model.dvalin.threads[0].messages.at(-1).who==='dwarf'",timeout=7000)
                    assert 'Per order it is.' in page.locator('.pane').inner_text()
                    # Keyboard, draft attachments, and one shared action/model across renderers.
                    if design=='a': act(page,'back')
                    if design=='b': act(page,'cancel-reply') if page.locator('[data-action=cancel-reply]').count() else None
                    if design=='c': field=page.locator('textarea[data-draft=""]')
                    else: field=page.locator('textarea[data-draft=""]')
                    field.fill('New detail')
                    field.press('Shift+Enter')
                    field.type('Second line')
                    assert '\n' in field.input_value()
                    field.press('1')
                    assert field.input_value().endswith('1')
                    act(page,'attach','')
                    act(page,'screenshot','')
                    assert page.locator('[data-compose=""] .attachments img').count()==1
                    act(page,'remove-file','')
                    assert page.locator('[data-compose=""] .attachments').count()==0
                    act(page,'attach','')
                    act(page,'choose-file','')
                    page.locator('#file-picker').set_input_files({'name':'note.txt','mimeType':'text/plain','buffer':b'Notes'})
                    page.wait_for_selector('[data-compose=""] .attachment')
                    page.locator('textarea[data-draft=""]').press('Enter')
                    page.clock.fast_forward(5100)
                    wait_model(page,"model.dvalin.threads.at(-1).messages.length===2",timeout=7000)
                    assert 'note.txt' in page.locator('.pane').inner_text()
                    # Switching design retains the sent message.
                    other='c' if design!='c' else 'b'
                    page.locator(f'[data-action=design][data-value={other}]').click()
                    assert 'New detail' in page.locator('.pane').inner_text()
                    overflow(page)
                    act(page,'reset')
                    assert page.locator('[data-unread=tab]').count()==0
                    checks.append(f'{design.upper()} {theme} {width}px: options, counts, keyboard, attachments, shared state, reset, no overflow')
                    print(checks[-1],flush=True)
        # Rich attachment plumbing and a modal that closes with Escape.
        for design in 'abc':
            page.set_viewport_size({'width':390,'height':844})
            go(page,design=design,dwarf='dvalin',theme='dark')
            open_round(page,design)
            box=page.locator('[data-compose=round]')
            for event in ['paste','drop']:
                box.locator('textarea').evaluate('''(el,event)=>{const dt=new DataTransfer();dt.items.add(new File(['hello'],'pasted.txt',{type:'text/plain'}));const e=event==='paste'?new ClipboardEvent(event,{clipboardData:dt,bubbles:true,cancelable:true}):new DragEvent(event,{dataTransfer:dt,bubbles:true,cancelable:true});el.dispatchEvent(e)}''',event)
            assert box.locator('.attachment').count()==2
            act(page,'attach','round');act(page,'screenshot','round')
            page.locator('textarea[data-draft=round]').fill('Here is the receipt.')
            page.locator('textarea[data-draft=round]').press('Enter')
            page.locator('.sent-image').last.click()
            assert page.locator('dialog').is_visible()
            page.keyboard.press('Escape')
            assert not page.locator('dialog').is_visible()
            # Todo actions keep all counters in agreement.
            if design=='a': act(page,'thread','login')
            if design=='b': act(page,'reply','login')
            act(page,'copy','login')
            expect(page.locator('#toast')).to_have_text('Command copied.')
            act(page,'run','login')
            assert page.locator('#toast').inner_text()=='Would open the command review.'
            act(page,'done','login')
            assert page.locator('[data-unread=tab]').count()==0
            assert page.locator('[data-action=needs]').inner_text()=='Nothing needs you'
            assert page.evaluate('model.dvalin.statuses[0][1]')=='Finishing the tax module and testing refunds.'
            wait_model(page,"model.dvalin.threads.find(t=>t.id==='login').state==='finished'",timeout=7000)
            # Graveyard never contributes to needs; ghost remains gone, revival works.
            go(page,design=design,dwarf='tova',theme='light')
            assert page.locator('[data-unread=tab]').count()==0
            assert page.locator('textarea').count()==0
            assert 'never answered' in page.locator('.pane').inner_text().lower()
            act(page,'ghost')
            assert page.locator('textarea').count()==1
            page.locator('textarea').fill('Why was it kept?');page.locator('textarea').press('Enter')
            wait_model(page,"model.tova.threads[0].messages.some(m=>m.memory)")
            assert "From Tova's memory" in page.locator('.pane').inner_text()
            assert 'in the graveyard' in page.locator('.header-actions').inner_text()
            act(page,'revive')
            assert page.locator('textarea').count()==1
            page.locator('textarea').fill('Check the old index');page.locator('textarea').press('Enter')
            assert page.locator('.header-actions .pill').inner_text()=='working'
            # Empty, idle read receipt and working read timing.
            for who in ['orrin','dagny']:
                go(page,design=design,dwarf=who,theme='dark')
                if who=='orrin': assert 'Nothing from Orrin yet.' in page.locator('.pane').inner_text()
                page.locator('textarea[data-draft=""]').fill('Please check this')
                page.locator('textarea[data-draft=""]').press('Enter')
                if who=='orrin': assert 'Read 16:12' in page.locator('.pane').inner_text()
                else:
                    assert 'Dagny reads it at the next step' in page.locator('.pane').inner_text()
                    wait_model(page,"model.dagny.threads.at(-1).messages[0].delivery==='Read 16:12'",timeout=4500)
                wait_model(page,f"model.{who}.threads.at(-1).messages.length===2",timeout=7000)
                assert "Got it. I'll take it from here." in page.locator('.pane').inner_text()
            checks.append(f'{design.upper()}: paste/drop, image modal, copy/run/done, graveyard memory/revival, idle and working delivery timers')
            print(checks[-1],flush=True)
        # Stream quoting and thread isolation.
        go(page,design='b',dwarf='dvalin',theme='dark')
        page.locator('[data-action=filter][data-id=refund]').last.click()
        assert page.locator('[data-action=everything]').is_visible()
        assert page.locator('#message-round-0').count()==0
        act(page,'everything')
        assert page.locator('#message-round-0').count()==1
        # All named URL states and tabs.
        for design in 'abc':
            for state in ['replying','answered','history']:
                go(page,design=design,dwarf='dvalin',theme='dark',show=state)
                if state=='replying': assert page.locator('[data-compose=round] .attachments img').count()==1
                if state=='answered': assert 'Per order it is.' in page.locator('.pane').inner_text()
                if state=='history':
                    assert 'Looks good.' in page.locator('.pane').inner_text()
                    if design=='a': assert page.locator('.next').count()==0
            page.locator('[data-action=tab][data-value=chat]').click()
            assert 'Clan event:' in page.locator('.pane').inner_text()
            page.locator('[data-action=tab][data-value=screen]').click()
            assert 'Screen preview appears here.' in page.locator('.pane').inner_text()
        checks.append('URL demos, stream quote isolation and return, Chat/Screen tabs')
    shots=HERE/'shots';shots.mkdir(exist_ok=True)
    for design in 'abc':
        for state in ['dvalin','replying','answered','history','tova','orrin']:
            page.set_viewport_size({'width':560,'height':1280})
            params={'design':design,'dwarf':state if state in ['tova','orrin'] else 'dvalin','theme':'dark','frame':'pane'}
            if state in ['replying','answered','history']:params['show']=state
            go(page,**params)
            if state=='history' and design=='c': page.locator('.history-expanded').scroll_into_view_if_needed()
            overflow(page)
            page.screenshot(path=str(shots/f'{design}-{state}.png'))
    for name,params,dimensions in [
        ('c-dagny',{'dwarf':'dagny','frame':'pane'},(560,1280)),
        ('c-dvalin-light',{'theme':'light','frame':'pane'},(560,1280)),
        ('c-window',{},(1440,900)),
        ('c-mobile',{},(390,844))]:
        page.set_viewport_size({'width':dimensions[0],'height':dimensions[1]})
        go(page,**({'design':'c','dwarf':'dvalin','theme':'dark'}|params))
        overflow(page)
        page.screenshot(path=str(shots/f'{name}.png'))
    assert not errors,errors
    assert not network,network
    report={'checks':checks,'console_errors_and_warnings':errors,'external_network_requests':network,'capture':'Headless Chromium, file://, device scale factor 2','browser_screenshots':22,'overview':'shots/overview.png (composed separately at 2x)'}
    if not args.shots_only:
        (HERE/'verification.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2),flush=True)
    browser.close()
