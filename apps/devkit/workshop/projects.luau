-- Only bundled examples and the host-selected Game entry. Never evaluate a file.
return function(ui,s,examples,refreshAssets)
    local selected, column, line, offset, pages = 1,0,1,1,{}
    local function reset()
        column,line,offset,pages = 0,1,1,{}
    end
    return function(row,rows,event,key,x,y,width,height)
        if s.romName and not s.pose then
            reset()
            s.pose,s.layer,s.orbit,s.showMesh,selected = 0,0,0,false,1
        end
        local inspecting = s.panel=='ledger'
        local ledger = inspecting and s.costs
        local ancestor = if inspecting then 'back' else nil
        -- A new report or diagnostic starts on its first page.
        if inspecting and not s.section then
            reset()
            s.section = s.importError and 'failure' or 'summary'
        end
        local streams, trackers, samples = ledger and ledger[4], ledger and ledger[5], ledger and ledger[7]
        local exporting = s.panel=='export'
        local testing = s.panel=='test'
        local item = examples[s.example]
        local pos, nextLine, top = offset,line,48
        local actions = {}
        local columns = (width-80)//8
        if columns < 1 then columns = 1 end
        if columns > 160 then columns = 160 end
        if event=='paint' then s.frameBox=nil end
        if exporting then
            row('cancelExport','Cancel',8,8,80,32)
            if not s.importing then
                row(s.replacing and 'replace' or 'submit',s.replacing and 'Replace' or 'Export',92,8,88,32)
            end
            row(false,s.replacing and 'Replace this file in the current folder?' or 'Export saved project to current folder',8,48,width-16,28)
            local name = s.input:gsub('[\128-\255]','?')..(s.typing and '_' or '')
            for i=1,#name,columns do
                row(false,name:sub(i,i+columns-1),8,84+((i-1)//columns)*24,width-16,24,true)
            end
            if s.typing then row(false,'File name including .axrom ('..s.folderLimit..' bytes max)',8,204,width-16,28) end
        elseif testing then
            if s.running then
                row('stop','Cancel',8,8,80,32)
                local status = s.stopping and 'Cancelling...' or s.preparing and 'Preparing tests...' or
                    s.replaying and 'Replaying failure in Console...' or 'Testing saved project...'
                row(false,status,96,8,width-104,32)
            else
                row('back','Scene',8,8,76,32)
                row('reload','Reload',88,8,76,32)
                if s.cases then
                    row('suite','Run suite',168,8,96,32)
                    row('case','Run case',268,8,88,32)
                    if s.canReplay then row('replay','Replay failure',360,8,136,32) end
                    row('prevCase','Previous case',8,48,128,28)
                    row('nextCase','Next case',140,48,96,28)
                    row('frames',s.frames and 'Frames: on' or 'Frames: off',240,48,112,28,s.frames)
                    if s.sample then row('compare',s.comparing and 'Report' or (s.sample.expected and 'Compare' or 'View'),356,48,96,28,s.comparing) end
                    row(false,s.index..' / '..#s.cases,456,48,width-464,28)
                    local name = s.cases[s.index]
                    top = 80
                    for i=1,#name,columns do
                        row(false,name:sub(i,i+columns-1),8,top,width-16,24,true)
                        top += 24
                    end
                end
            end
        elseif s.running and s.preparing then
            row('stop','Cancel',8,8,80,32)
            row(false,s.stopping and 'Cancelling...' or 'Preparing game...',96,8,width-104,32)
        elseif s.running then
            row('stop','Stop',8,8,76,32)
            row('restart','Restart',88,8,84,32)
            row(false,s.romName and 'Console / '..s.romName or item and item.name or 'Saved project',184,8,width-192,32)
        else
            row('back',s.assets and 'Assets' or project and 'Scene' or 'Back',8,8,76,32)
            if s.romName then
                row(false,'ROM / Read only / '..s.romName,8,48,width-16,28,true)
                top = 80
                if s.romLine then
                    row('run','Open in Console',88,8,144,32)
                    if s.model then row('model',s.showMesh and 'Report' or 'Preview',236,8,88,32) end
                    if s.romIndex and s.romCount>1 then
                        row('previousMesh','Previous mesh',328,8,120,32)
                        row('nextMesh','Next mesh',452,8,96,32)
                        row(false,'Mesh '..s.romIndex..' / '..s.romCount..'   '..s.romMesh,8,top,width-16,28)
                        top += 32
                    end
                    if s.showMesh then
                        row('orbit','Orbit',8,top,68,28)
                        if s.layers>0 then row('layer',s.layer==0 and 'Default surface' or 'Base layer '..s.layer,80,top,184,28) end
                        if s.poses>0 then row('pose','Clip '..(s.pose//2+1)..' / Pose '..(s.pose%2+1),268,top,184,28) end
                        s.view,s.draws = {8,top+32,width-16,height-top-74},{}
                    end
                else
                    row(false,'Drop a complete .axrom to retry.',8,80,width-16,26)
                end
            elseif inspecting then
                local failed = s.section=='failure'
                local heading = if failed then (s.exportFailed and 'Export failed' or 'Refresh failed')
                    elseif ledger[3] then 'Last import / Outdated sizes in bytes'
                    elseif ledger[6] then 'Export / '..ledger[6] else 'Saved project / Bytes'
                row(false,heading,88,8,width-188,32)
                if s.assets and (not ledger or ledger[3]) and not s.importing then
                    row('refresh','Refresh',width-96,8,88,32)
                elseif ledger and ledger[6] and not ledger[3] and not s.importError and not s.importing then
                    row(s.playtesting and 'endTest' or 'playtest',s.playtesting and 'End test' or 'Playtest',width-96,8,88,32)
                end
                if ledger and (streams or trackers or samples or s.importError) then
                    if streams then row('streams','Streams',8,48,84,28,s.section=='streams') end
                    if trackers then row('trackers','Trackers',96,48,88,28,s.section=='trackers') end
                    if samples then row('samples','Samples',188,48,88,28,s.section=='samples') end
                    local x1 = if samples then 280 else 188
                    row('summary','Project',x1,48,88,28,s.section=='summary')
                    if s.importError then row('failure','Import error',x1+92,48,120,28,failed) end
                    top = 80
                end
            elseif item then
                row('run',item.window and 'Run' or 'Check',88,8,76,32)
                row('copy','Duplicate',168,8,92,32)
                row(false,item.name..'  /  Read only',272,8,width-280,32)
                -- Wrap the actual button widths so a long title doesn't
                -- squeeze the other labels or push the source off screen.
                local left = 8
                local function tab(id,label,i,active)
                    local w = 16 + 8*#label
                    if left>8 and left+w>width-8 then left,top = 8,top+34 end
                    row(id,label,left,top,w,30,active)
                    left += w+4
                    actions[id] = i
                end
                for i,e in examples do
                    tab('example:'..e.name,e.capability,i,i==s.example)
                end
                left,top = 8,top+36
                for start = 1,#item.description,columns do
                    row(false,item.description:sub(start,start+columns-1),8,top,width-16,20)
                    top += 20
                end
                for i,name in item.files do
                    tab('file:'..name,name,i,i==selected)
                end
                top += 34
            else
                if s.playtesting then
                    row('endTest','End test',88,8,86,32)
                else
                    row('run','Run saved',88,8,86,32)
                    row('check','Check',178,8,64,32)
                end
                row(false,'main.luau  /  Read only',250,8,width-258,32)
            end
        end
        if testing and s.sample and s.comparing then
            local sample=s.sample
            row(false,sample.label,8,top,width-16,24)
            local y=top+56
            if sample.expected then
                row(false,sample.expected,8,top+28,264,24)
                row(false,sample.actual,280,top+28,width-288,24)
                y=top+94
            else
                row(false,'Captured without reference pixels',8,top+28,width-16,24)
            end
            local w,h=sample.width,sample.height
            if w>width-16 then w,h=width-16,(width-16)*h//w end
            if h>height-40-y then w,h=(height-40-y)*w//h,height-40-y end
            if event=='paint' and width>16 and height>40+y then
                s.frameBox={8,y,if w<1 then 1 else w,if h<1 then 1 else h}
            end
        end
        if item and not s.source then s.source = item.source(selected) end
        local src = testing and not s.comparing and s.report or ledger and ledger[2] or s.source
        local wrap = testing or (inspecting and s.section~='summary')
        local measured = inspecting and (s.section=='failure' and s.refusedSize or s.section=='budget' and ledger[10])
        if measured then
            local pin = s.sizePin
            row('pinSize',pin and 'Clear pin' or 'Pin size',8,top,104,28)
            local change = 'Keep this size to compare after Refresh'
            if pin then
                local diff = pin-measured
                change = 'Pinned '..pin..' B   '..(if diff>0 then diff..' B saved'
                    elseif diff<0 then -diff..' B larger' else 'No change')
            end
            row(false,change,116,top,width-124,28)
            top += 32
        end
        if inspecting then
            if s.section=='failure' then src=s.importError
            elseif s.section=='budget' then src=ledger[9]
            elseif s.section=='streams' then src=streams
            elseif s.section=='trackers' then src=trackers
            elseif s.section=='samples' then src=samples end
        end
        if (src or s.romLine) and not s.running and not s.showMesh then
            local entry = s.panel=='source' and src
            local length = entry and entry.bytes or src and #src or 0
            -- A generated line can span the whole file. Reuse this page on cursor and paint events.
            if entry and (entry.line~=line or entry.column~=column or entry.width~=columns) then
                entry.line,entry.column,entry.width,entry.rows = line,column,columns,{}
            end
            local more = false
            local report = s.romLine and s.romLine(nextLine-1)
            while (report or pos<=length) and top+24 <= height-76 and nextLine-line < 24 do
                local label,eol,right
                if entry then
                    local saved = entry.rows[nextLine]
                    if not saved then
                        saved = {entry.row(pos,column,columns)}
                        entry.rows[nextLine] = saved
                    end
                    label,eol,right = saved[1],saved[2],saved[3]
                else
                    local text = report or src
                    eol = report and #text+1 or text:find('\n',pos,true) or #text+1
                    local last = if text:sub(eol-1,eol-1)=='\r' then eol-2 else eol-1
                    label = text:sub(pos+column,if last<pos+column+columns then last else pos+column+columns-1)
                    right = last-pos+1 > column+columns
                end
                label = label:gsub('[\128-\255]','?')
                if right then
                    if wrap then
                        -- Keep ledger fields together when they fit on a fresh line.
                        if inspecting then label=label:match('^.* ') or label end
                        eol=pos+#label-1
                    else more=true end
                end
                -- The CLI bar is rounded to whole characters. Scale its exact
                -- byte counts to the pixels available in this window.
                local title,bytes,unit
                if measured then
                    title,bytes,unit = label:match('^([%a ]+) %[[#.]+%] (%d+) (.+)$')
                end
                local scale = unit and (unit=='B' and measured or unit:match('^/ ([1-9]%d*) B$'))
                if scale then
                    local n = rows.n
                    row(false,title..'  '..bytes..' '..unit,8,top,width-16,23)
                    if event=='paint' and rows.n>n and width>32 then
                        local fill = (width-32)*bytes//scale
                        if fill<1 then fill=1 elseif fill>width-32 then fill=width-32 end
                        local color = if s.section=='failure' then 0xff975fff else 0x28c6a3ff
                        rows[rows.n].parts = {
                            {8,top,width-16,23,0x0b1524ff},
                            {16,top+19,width-32,3,0x24384dff},
                            {16,top+19,fill,3,color},
                        }
                    end
                else
                    row(false,(wrap or report) and label or string.format('%5d  ',nextLine)..label,8,top,width-16,23)
                end
                pos,nextLine,top = report and 1 or eol+1,nextLine+1,top+24
                report = s.romLine and s.romLine(nextLine-1)
            end
            if not s.typing then
                if #pages>0 then row('prev','Previous',8,height-72,86,28) end
                if report or pos<=length then row('next','Next',98,height-72,64,28) end
                if column>0 then row('left','Left',166,height-72,60,28) end
                if more then row('right','Right',230,height-72,60,28) end
                if ledger and s.section~='failure' then
                    row('budget',s.section=='budget' and 'Details' or 'ROM size',width-116,height-72,108,28)
                end
            end
        end
        if event == 'paint' then
            if s.typing and not exporting then
                local prompt = 'New folder ('..s.folderLimit..' bytes max): '
                local visible = columns-#prompt
                if visible < 1 then visible = 1 end
                row(false,prompt..s.input:sub(-visible):gsub('[\128-\255]','?')..'_',8,height-68,width-16,28)
            end
            local audio = inspecting and (s.section=='streams' or s.section=='trackers' or s.section=='samples')
            local status = if audio and s.message=='' then ledger[1] else s.message
            row(false,s.confirm or status,8,height-34,width-16,28)
            return ancestor
        end
        if exporting and (not s.typing or (event~='text' and event~='Backspace')) then
            local a = ui.update(rows,s,event,x,y,'cancelExport')
            if event=='Escape' then a='cancelExport' end
            if a then
                s.capture=nil
                if a=='cancelExport' then
                    s.request=s.importing and 'cancelImport' or 'cancelExport'
                    s.panel,s.focus,s.typing,s.replacing=nil,'export',nil,nil
                elseif not s.overflow then s.request=s.replacing and 'replace' or 'export' end
            end
            return
        end
        if event == 'Escape' then
            if s.typing then s.typing,s.message=nil,'' return end
            if s.running then s.request='stop' return end
        elseif s.typing then
            if event=='text' then
                -- Keep one excess byte editable so Backspace restores a full name.
                if s.overflow or #s.input+#key>s.folderLimit+1 then
                    s.overflow=true
                    s.message=s.folderLimit..' bytes maximum. Backspace to shorten.'
                    return
                end
                s.input,s.message=s.input..key,''
            elseif event=='Backspace' then
                s.input,s.message,s.overflow=s.input:gsub('[%z\1-\127\194-\244][\128-\191]*$',''),'',nil
            elseif event=='Enter' and not s.overflow then
                s.request='copy'
            end
            return
        end
        local a = ui.update(rows,s,event,x,y,ancestor)
        if event=='Escape' then a='back' end
        if not a then return end
        s.capture,s.message,s.overflow=nil,'',nil
        if testing then
            if a=='compare' then
                s.comparing=not s.comparing
                if s.comparing then s.index=s.sample.caseIndex end
                reset()
                return
            end
            if a~='next' and a~='prev' then s.comparing,s.sample=false,nil end
            if a=='frames' then
                s.frames,s.report,s.canReplay=not s.frames,nil,false
                reset()
                return
            elseif a=='back' then
                s.frames=false
                s.panel,s.focus,s.request,s.cases,s.report=nil,'test','leaveTests',nil,nil
                reset()
                return
            elseif a=='prevCase' or a=='nextCase' then
                s.report,s.canReplay=nil,false
                s.index=(s.index-1+(a=='nextCase' and 1 or -1))%#s.cases+1
                reset()
                return
            elseif a=='reload' or a=='suite' or a=='case' or a=='replay' or a=='stop' then
                s.request,s.report,s.replaying=a,nil,a=='replay'
                reset()
                return
            end
        end
        if a=='back' then
            s.section=nil
            s.focus = inspecting and (s.assets and 'ledger' or 'export') or s.assets and 'sceneBack' or s.romName and 'tree'
                or item and 'examples' or 'source'
            s.romName,s.romLine,s.model,s.showMesh = nil,nil,nil,nil
            s.romIndex,s.romCount,s.romMesh = nil,nil,nil
            s.pose,s.poses,s.layer,s.layers,s.orbit = nil,nil,nil,nil,nil
            s.panel,s.source,s.example = nil,nil,nil
            selected=1
            reset()
        elseif a=='budget' then
            s.section = if s.section=='budget' then 'summary' else 'budget'
            reset()
        elseif a=='pinSize' then
            s.sizePin = if s.sizePin then nil else measured
        elseif a=='streams' or a=='trackers' or a=='samples' or a=='summary' or a=='failure' then
            s.section=a
            reset()
        elseif a=='refresh' then refreshAssets()
        elseif a=='previousMesh' or a=='nextMesh' then
            s.romIndex=(s.romIndex+(a=='nextMesh' and 0 or -2))%s.romCount+1
            s.model,s.romMesh,s.layers,s.poses=nil,nil,nil,nil
            s.pose,s.layer,s.orbit,s.request=0,0,0,'romMesh'
        elseif a=='model' then s.showMesh=not s.showMesh
        elseif a=='layer' then s.layer=(s.layer+1)%(s.layers+1)
        elseif a=='pose' then s.pose=(s.pose+1)%s.poses
        elseif a=='orbit' then s.orbit+=0.25
        elseif a=='playtest' or a=='endTest' then s.request=a
        elseif a=='run' or a=='check' or a=='stop' or a=='restart' then
            if a~='restart' and a~='stop' then s.mode=if s.romName and a=='run' then 'console' else a end
            s.request=if a=='stop' then a else s.mode
        elseif a=='copy' then s.typing,s.input=true,''
        elseif actions[a] then
            if a:match('^example:') then s.example,selected=actions[a],1 else selected=actions[a] end
            s.source=nil
            reset()
        elseif a=='next' then
            pages[#pages+1]={line,offset}
            line,offset,column=nextLine,pos,0
            s.focus='prev'
        elseif a=='prev' then
            line,offset,column=pages[#pages][1],pages[#pages][2],0
            pages[#pages]=nil
            s.focus='next'
        elseif a=='left' then column=if column>columns then column-columns else 0
        elseif a=='right' then column+=columns
        end
    end
end
