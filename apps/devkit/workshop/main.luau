return function(ui, s, preview, replace, quote, number, projectPoint, examples, projects, catalog)
    local function refreshAssets()
        if s.costs then s.costs[3]=true end
        s.request='refresh'
    end
    local function exportSaved()
        if s.dirty then s.message='Save changes before export.'
        elseif s.importing then s.message='Wait for Refresh or cancel it.'
        else
            s.panel,s.focus,s.typing,s.input,s.message,s.overflow='export','submit',true,'','',nil
        end
    end
    local panel = projects(ui,s,examples,refreshAssets)
    local file = 'ax.toml'
    local records, fields, ids, names = {}, {}, {}, {}
    local doc, edit, drag, hidden, picker, palette
    local colors = {}
    local children = {}
    s.focus, s.zoom, s.angle, s.activations = 'tree', 6, 0, 0
    s.world, s.message = {}, ''

    local function refresh()
        doc = assert(project.read(file))
        s.dirty = doc.dirty
        records = doc.scene and doc.scene.records or {}
        fields = doc.scene and doc.scene.fields or {}
        s.world = assert(preview(doc.source))
        ids, names, colors, children = {}, {}, {}, {}
        -- Optional project convention: record references to RGB24 base colors.
        local base = fields.base
        palette = fields.material == 'record' and base and base.min == 0 and base.max == 16777215
        for id,r in records do
            ids[#ids+1] = id
            local parent = r.parent or ''
            local group = children[parent] or {}
            group[#group+1] = id
            children[parent] = group
            local rgb = palette and r.properties and r.properties.base
            if rgb and rgb%1 == 0 then colors[id] = rgb end
        end
        for name in fields do names[#names+1] = name end
        if not records[s.selected] then s.selected = ids[1] end
    end
    local meshes, index, sources = {}, {}, {}
    if project then
        meshes, sources = catalog.meshes or {}, catalog.assets
        for i,id in meshes do index[id] = i end
        s.mesh = meshes[1]
        refresh()
    end

    local pending
    local function changed(selectId)
        s.message, edit, s.confirm, picker = '', nil, nil, nil
        if selectId then s.selected = selectId end
        refresh()
    end

    local function change(op, source, selectId)
        local ok, err = project[op](file, doc.revision, source)
        if ok == false then
            pending = {focus=s.focus, group=s.group, selectId=selectId}
            s.request,s.saving,s.message,s.focus='checkEdit',doc.revision,'Checking assets... Esc to cancel','cancelSave'
        elseif not ok then
            if err.context == 'records' and err.field == 'id' then
                s.message = 'ID 1-32: a-z then a-z 0-9 _ or -'
                return
            end
            s.message = (err.record and err.record..' / ' or '')..(err.field and err.field..': ' or '')..err.detail
            return
        else changed(selectId) end
    end

    local defaults = {translation={0,0,0}, rotation={0,0,0,1}, scale={1,1,1}}
    local function vector(key, axis, value)
        if records[s.selected][key] then return replace(doc.source,s.selected,false,key,value,axis) end
        local a = defaults[key]
        local text = '['
        for i = 1, #a do
            text ..= (if i == axis then value else a[i])..','
        end
        return replace(doc.source,s.selected,false,key,text..']')
    end

    local function commit()
        local value = edit.text
        if edit.create then
            if records[value] then s.message = 'ID already exists: '..value return end
            local record = 'kind = "region"'
            if edit.create == 'place' then
                local parent = records[s.selected].kind == 'region' and s.selected or records[s.selected].parent
                local count = 0
                for _,r in records do if r.mesh and r.parent == parent then count += 1 end end
                record = 'kind = "marker", mesh = '..quote(s.mesh)..', translation = ['..(2*count-1)..', 0, 0]'
                if parent then record ..= ', parent = '..quote(parent) end
            end
            local src,err = replace(doc.source,nil,false,value,'{ '..record..', properties = {} }')
            if src then change('edit',src,value) else s.message = err end
            return
        end
        local src, err
        if edit.kind == 'number' then
            local n = number(value)
            if not n then s.message = s.selected..' / '..edit.key..': Enter a valid finite number' return end
            if palette and not edit.axis and edit.key == 'base' and n%1 ~= 0 then
                s.message = 'Base color: Enter an RGB24 integer'
                return
            end
            if edit.axis then src,err = vector(edit.key,edit.axis,value)
            else src,err = replace(doc.source,s.selected,true,edit.key,value) end
        else
            src,err = replace(doc.source,s.selected,true,edit.key,quote(value))
        end
        if src then change('edit',src) else s.message = err end
    end

    return function(event, key, x, y, width, height)
        local rows = {n=0}
        local function row(id,label,l,t,w,h,selected,right,bottom,group)
            ui.row(rows,id,label,l-l%1,t-t%1,w-w%1,h-h%1,right or width,bottom or height,selected,group or id)
        end
        local function paint(ancestor)
            local focus = ui.resolve(rows,s,nil,nil,ancestor)
            for i = 1,rows.n do
                local r = rows[i]
                if i == focus then r[6] = 0x12578aff elseif r.selected then r[6] = 0x075040ff end
            end
        end
        if event == 'down' or event == 'Enter' or event == 'text' or event == 'Escape' or event == 'Backspace' then s.confirm = nil end
        if event == 'close' then
            s.close = not (s.dirty or s.typing or s.playtesting) or s.confirm ~= nil
            if not s.close then
                s.confirm = if not s.playtesting then 'Unsaved. Close again to discard.'
                    elseif s.dirty or s.typing then 'Close again to discard and end test.'
                    else 'Close again to end playtest.'
            end
        end
        if event == 'playtestEnded' then
            s.playtesting = false
            if s.focus == 'endTest' then s.focus = if s.panel then 'back' else 'export' end
            -- Keep the current prompt when Console closes during an edit.
            if not (edit or picker or drag or s.saving or s.typing or s.importing) then s.message = key end
            return rows
        end
        if event == 'checked' or event == 'cancelled' then
            s.saving,s.capture = nil,nil
            if event == 'cancelled' then key = pending and 'Edit cancelled.' or 'Save cancelled.' end
            if pending then
                s.focus,s.group = pending.focus,pending.group
                if key then s.message = key else changed(pending.selectId) end
                pending = nil
            else
                s.focus,s.message = 'save',key or 'Saved.'
                if not key then
                    s.dirty,s.confirm = false,nil
                    if s.costs then s.costs[3]=true end
                end
            end
            return rows
        end
        if s.opening then
            if drag then s.world,drag = drag.original,nil end
            if event=='blur' or event=='resize' then s.capture=nil end
            s.view,s.frameBox = nil,nil
            local left,top = (width-320)/2,height/2-44
            if s.opening == 'stopping' then
                row(nil,'Cancelling...',left,top,320,32)
            else
                row(nil,'Opening project...',left,top,320,32)
                row('cancelOpen','Cancel',left,top+40,128,32)
                if event=='paint' then
                    paint('cancelOpen')
                else
                    local modal = {focus='cancelOpen',capture=s.capture}
                    if event=='Escape' or ui.update(rows,modal,event,x,y)=='cancelOpen' then
                        s.request,s.opening = 'cancelOpen','stopping'
                    end
                    s.capture = modal.capture
                end
            end
            return rows
        end
        if s.saving and (event == 'Escape' or event == 'close') then
            s.request,s.capture = 'cancelSave',nil
            return rows
        end
        if s.romName and drag then s.world,drag = drag.original,nil end
        local cancelPointer = event=='blur' or event=='resize' or event=='close' or event=='Escape'
        if cancelPointer then s.capture=nil end
        if s.panel or s.running then
            s.view = {0,0,0,0}
            local ancestor = panel(row,rows,event,key,x,y,width,height)
            if event=='paint' then paint(ancestor) end
            return rows
        end
        -- Text input and drag previews don't consume the layout. Paint builds it once.
        if edit and not s.saving and (event == 'text' or event == 'Backspace') then
            if event == 'text' and #edit.text + #key > 255 then edit.overflow = true end
            if edit.overflow then
                if event == 'Backspace' then edit.overflow,edit.text,s.message = nil,'',''
                else s.message = (s.selected or file)..' / '..edit.key..': 255 UTF-8 bytes maximum. Backspace to retype.' end
            elseif event == 'text' then edit.text ..= key s.message = ''
            else edit.text = edit.text:gsub('[%z\1-\127\194-\244][\128-\191]*$', '') s.message = ''
            end
            return rows
        end
        if drag and not s.saving and (event == 'move' or event == 'up') then
            drag.value = drag.start + (x-drag.x)/40
            local src,err = vector('translation',1,string.format('%.17g',drag.value))
            local worlds
            if src then worlds,err = preview(src) end
            s.world,s.message = worlds or drag.original,err or ''
            if event == 'up' then
                s.world = drag.original
                if worlds and drag.start ~= drag.value then change('edit',src) end
                drag,s.capture = nil,nil
            end
            return rows
        end
        local narrow = width < 900
        local left = hidden and 8 or (narrow and 156 or 206)
        local right = narrow and width-8 or width-304
        local bottom = narrow and height-322 or height-42
        s.view = {left,52,right-left,bottom-52}
        if not s.assets then
            local w = doc and width < 680 and 48 or width < 610 and 112 or 168
            row('tree',w==48 and 'Tree' or w==112 and 'Hierarchy' or hidden and 'Show hierarchy' or 'Hide hierarchy',width-w-8,8,w,32,hidden)
        end
        if not records[s.selected] then s.selected=ids[1] end
        if not index[s.mesh] then s.mesh=meshes[1] end

        local controls = {}
        local visible = {}
        local stacked = {}
        local node = records[s.selected]
        local choices, previousChoices, nextChoices
        if s.assets then
            local i = index[s.mesh]
            -- An external edit can remove every mesh. Keep the Refresh/Cancel group intact.
            local ancestor = if not i and s.group ~= 'import' then 'sceneBack' else nil
            row('sceneBack','Scene',8,8,74,32)
            if s.importError or s.costs then
                row('ledger',s.importError and 'Import error' or s.costs[3] and 'Last import' or s.costs[8] and 'Warnings' or 'Saved sizes',86,8,106,32)
            end
            row(s.importing and 'cancelImport' or 'refresh',s.importing and 'Cancel' or 'Refresh',196,8,88,32,false,width,height,'import')
            local costsTop = 110
            if i then
                row('previousMesh','Previous',8,52,82,28)
                row('nextMesh','Next',94,52,60,28)
                row('orbit','Orbit',158,52,64,28)
                row('in','Zoom +',226,52,70,28)
                row('out','Zoom -',300,52,70,28)
                local title = 'Mesh  '..i..' / '..#meshes..'   '..s.mesh
                local path = sources[s.mesh]
                if (#title+3+#path)*8 > width-24 then
                    row(false,title,8,84,width-16,26)
                    row(false,path,8,costsTop,width-16,24)
                    costsTop += 24
                else row(false,title..'   '..path,8,84,width-16,26) end
            end
            row('export','Export',288,8,76,32)
            if s.costs then
                row(false,s.costs[s.mesh] or '',8,costsTop,width-16,24)
                row(false,(s.costs[3] and 'Outdated: ' or '')..s.costs[1],8,costsTop+24,width-16,24)
            end
            s.view = {8,costsTop+50,width-16,height-costsTop-114}
            s.draws = i and {{nil,false,0xbbeeff,i}} or {}
            if event == 'paint' then
                local n = (width-24)//8
                local status = s.confirm or s.message
                row(false,status:sub(1,n),8,height-58,width-16,24)
                row(false,status:sub(n+1,2*n),8,height-34,width-16,24)
                paint(ancestor)
            else
                local action = ui.update(rows,s,event,x,y,ancestor)
                if action then s.capture=nil end
                if action=='sceneBack' or event=='Escape' then
                    s.assets,s.angle,s.zoom,s.focus = nil,s.sceneAngle,s.sceneZoom,'assets'
                elseif action=='export' then exportSaved()
                elseif action=='ledger' then s.panel,s.focus,s.message='ledger','back',''
                elseif action=='cancelImport' then s.request=action
                elseif action=='refresh' then refreshAssets()
                elseif action=='nextMesh' then s.mesh=meshes[i%#meshes+1]
                elseif action=='previousMesh' then s.mesh=meshes[(i-2)%#meshes+1]
                elseif action=='orbit' then s.angle+=0.25
                elseif action=='in' and s.zoom>0.01 then s.zoom*=0.8
                elseif action=='out' and s.zoom<500 then s.zoom*=1.25 end
            end
            return rows
        end
        if doc then row('scene','New scene',8,8,98,32) end
        if not s.playtesting then row('examples','Examples',8,height-34,80,28) end
        if doc then
            row('source','Source',92,height-34,64,28)
            if s.playtesting then
                row('endTest','End test',8,height-34,80,28)
                row(false,'Console',160,height-34,84,28)
            else
                row('run','Run saved',160,height-34,84,28)
            end
            row('undo','Undo',110,8,54,32)
            row('redo','Redo',168,8,54,32)
            row(s.saving and 'cancelSave' or 'save',s.saving and 'Cancel' or s.dirty and 'Save *' or 'Save',226,8,68,32)
            row('assets','Assets',298,8,68,32)
            if not s.playtesting then row('test','Test',370,8,54,32) end
            row('export','Export',428,8,72,32)
            row('orbit','Orbit',left+4,56,58,26)
            row('in','Zoom +',left+66,56,70,26)
            row('out','Zoom -',left+140,56,70,26)
            if right-left >= 348 then row('high',s.high and 'Side' or 'Top',left+214,56,58,26,s.high) end
            if not hidden then
                if s.mesh and node then row('place','Place '..s.mesh,8,54,left-16,32) end
                local line = 92
                local function tree(parent, depth)
                    for _,id in children[parent] do
                        if line >= bottom then break end
                        visible[id] = true
                        row('node:'..id,string.rep('  ',depth)..id,8,line,left-16,26,s.selected == id,left,bottom,'node:'..parent)
                        line += 28
                        if children[id] then tree(id,depth+1) end
                    end
                end
                if children[''] then tree('',0) end
            end
            s.draws = {}
            -- Probe only adjacent cells; repeated clicks cycle denser clusters.
            local slots = {}
            local heightSlots = (bottom-86)//24
            local columns = (right-left)//66
            local handle
            for _,id in ids do
                local w = s.world[id]
                local u,v = projectPoint(s.view,s.angle,s.zoom,s.high,w[10],w[11],w[12])
                local r = records[id]
                if event=='paint' and r.mesh then
                    local base = fields.base
                    local direct = base and base.min==0 and base.max==16777215 and r.properties and r.properties.base
                    local rgb = r.properties and colors[r.properties.material] or (direct and direct%1==0 and direct or nil)
                    s.draws[#s.draws+1] = {w,id==s.selected,rgb,index[r.mesh]}
                end
                if columns > 0 and heightSlots > 0 and u >= left and u < right and v >= 86 and v < bottom then
                    local col = (u-left)//66
                    if col >= columns then col = columns-1 end
                    local base = col*heightSlots
                    local line = (v-86)//24+1
                    if line >= heightSlots then line = heightSlots-1 end
                    local slot = base+line
                    for offset = 1,2 do
                        if not slots[slot] then break end
                        slot = base+(line+offset)%heightSlots
                    end
                    local label = slots[slot]
                    if label then
                        local group = stacked[label.id] or {label.labelId}
                        group[#group+1] = id
                        stacked[label.id] = group
                        if id == s.selected then label.labelId,label.selected = id,true end
                        label[5] = '+'..label.labelId
                    else
                        row('point:'..id,id,left+col*66,86+(slot-base)*24,64,22,id==s.selected,right,bottom,'points')
                        label = rows[rows.n]
                        label.labelId = id
                        slots[slot] = label
                    end
                    if id == s.selected then handle = label end
                end
            end
            if handle then row('drag','Move X',right-68,56,64,26,true,right,bottom) end
            if node then
                local l,t = narrow and 8 or right+8,narrow and bottom+4 or 52
                local span = width-l-8
                local w = s.world[s.selected]
                local path = if node.parent then node.parent..' / '..s.selected else s.selected
                row(false,path,l,t,span,26,true)
                row(false,string.format('World  %.3g  %.3g  %.3g',w[10],w[11],w[12]),l,t+28,span,24)
                t += 54
                if s.mesh then
                    row('mesh','Mesh   '..(node.mesh or 'None'),l,t,span,26)
                    t += 28
                end
                for _,k in {'translation','rotation','scale'} do
                    local a = node[k] or defaults[k]
                    local cell = (span-84)/#a
                    row(false,k == 'translation' and 'Position' or k == 'rotation' and 'Rotation' or 'Scale',l,t,82,26)
                    for i = 1,#a do
                        local id = k..i
                        local n = if drag and k == 'translation' and i == 1 then drag.value else a[i]
                        controls[id] = {key=k,axis=i,kind='number',label=k..' '..('XYZW'):sub(i,i)}
                        row(id,string.format('%.4g',n),l+84+(i-1)*cell,t,cell-2,26,false,width,height,k)
                    end
                    t += 28
                end
                local start,origin = rows.n,t
                -- Navigation can fall back to a sibling. A live draft or choice owns its row.
                local function slice(anchor, total)
                    local count = (height-38-origin+2)//28
                    if total and count > 1 and total > count then count -= 1 end
                    local first = if anchor > count then anchor-count+1 else 1
                    return first,first+count-1
                end
                choices = function()
                    rows.n = start
                    local first,last = slice(picker.anchor, #picker.values)
                    local count = last-first+1
                    if count > 0 and #picker.values > count then
                        local top = origin+count*28
                        if first > 1 then
                            previousChoices = first-1
                            row('previousChoices','Previous',l,top,span//2-2,26,false,width,height,'choices')
                        end
                        if last < #picker.values then
                            nextChoices = if last+count > #picker.values then #picker.values else last+count
                            row('nextChoices','Next',l+span//2,top,span//2,26,false,width,height,'choices')
                        end
                    end
                    for i = first,last do
                        local value = picker.values[i]
                        if value == nil then break end
                        local top = origin+(i-first)*28
                        if value == false then
                            row('cancel','Keep '..picker.current,l,top,span,26,true,width,height-38,'choices')
                        else
                            row('choose:'..value,if value == '' then 'None' else value,l,top,span,26,value == picker.current,width,height-38,'choices')
                        end
                    end
                    return rows.n > start
                end
                if picker then
                    if not choices() and event ~= 'paint' then
                        s.focus,s.group,s.message,picker = picker.control,picker.group,'',nil
                        if event == 'Enter' then return rows end
                    end
                else
                    local first,last = slice(edit and edit.anchor or 1)
                    for i = first,last do
                        local k = names[i]
                        if not k then break end
                        local kind = fields[k]
                        if kind ~= 'string' and kind ~= 'record' then kind = 'number' end
                        local id = 'field:'..k
                        controls[id] = {key=k,kind=kind,anchor=i}
                        row(id,k..'   '..(node.properties and node.properties[k] or '-'),l,t,span,26,false,width,height-38,'fields')
                        t += 28
                    end
                end
            end
        end

        if cancelPointer then
            if drag then s.world = drag.original end
            drag = nil
            if event == 'Escape' then
                if picker then s.focus,s.group = picker.control,picker.group end
                edit,s.message,s.confirm,picker = nil,'',nil,nil
                return rows
            end
        end
        local ancestor
        local focused = doc and s.focus and s.focus:match('^node:(.+)$')
        if focused and records[focused] then
            local parent = records[focused].parent
            while parent and not visible[parent] do parent = records[parent].parent end
            if parent then ancestor = 'node:'..parent end
        end
        if event == 'paint' then
            local status = s.confirm or s.message
            if status == '' then status = if not doc then 'Drop a project to open or an .axrom to inspect' elseif edit then (edit.label or edit.key)..': '..edit.text..'_' else 'Drop an .axrom to inspect' end
            local start = doc and 250 or 92
            row(false,status,start,height-34,width-start-8,28)
            paint(ancestor)
            return rows
        end
        if s.saving then
            -- An Enter repeat from the submitting gesture must not click Cancel.
            if not (pending and event=='Enter') and ui.update(rows,s,event,x,y,ancestor)=='cancelSave' then s.request='cancelSave' end
            return rows
        end
        if edit then
            if event == 'Enter' and not edit.overflow and (edit.create or controls[s.focus]) then commit() end
            return rows
        end
        if drag then return rows end
        local action = ui.update(rows,s,event,x,y,ancestor)
        local group = stacked[action]
        if group then
            local i = 0
            for j,id in group do if id == s.selected then i = j break end end
            action = 'point:'..group[i%#group+1]
        end
        if event == 'down' and s.capture == 'drag' then
            local n = (node.translation or defaults.translation)[1]
            drag = {x=x,start=n,value=n,original=s.world}
        end
        if action then
            s.capture = nil -- Enter consumes the pending click before changing controls.
            s.activations += 1
        end
        if action and picker then
            if action == 'previousChoices' or action == 'nextChoices' then
                picker.anchor = if action == 'previousChoices' then previousChoices else nextChoices
                local value = picker.values[picker.anchor]
                s.focus,s.group = if value then 'choose:'..value else 'cancel','choices'
                return rows
            end
            local value = action:match('^choose:(.*)$')
            local choice = picker
            picker,s.message = nil,''
            if value or action == 'cancel' then
                s.focus,s.group = choice.control,choice.group
                if value and value ~= choice.current then
                    local src,err = replace(doc.source,s.selected,choice.control ~= 'mesh',choice.key,if value == '' then '' else quote(value))
                    if src then change('edit',src) else s.message = err end
                end
                return rows
            end
        end
        if action == 'mesh' or (controls[action] and controls[action].kind == 'record') then
            local mesh = action == 'mesh'
            local field = if mesh then 'mesh' else controls[action].key
            local current = if mesh then node.mesh or '' else node.properties and node.properties[field]
            local values = if mesh then {''} else ids
            if mesh then for _,id in meshes do values[#values+1]=id end end
            if not mesh and field == 'material' and palette then
                values = {}
                for _,id in ids do if colors[id] then values[#values+1] = id end end
                if #values == 0 then s.message = 'No records with an RGB24 base color' return rows end
                -- A valid reference can be outside the palette. Enter must keep it.
                if current and not colors[current] then values[#values+1] = false end
            end
            local anchor = 1
            while current and values[anchor] and values[anchor] ~= current do anchor += 1 end
            picker = {control=action,group=s.group,key=field,current=current,values=values,anchor=anchor}
            if choices() then
                local value = values[picker.anchor]
                local index = ui.resolve(rows,{focus=if value then 'choose:'..value else 'cancel',group='choices'})
                s.focus,s.group = rows[index].id,'choices'
                s.message = 'Select '..field..' or press Escape to cancel'
            else
                picker = nil
            end
        elseif action == 'export' then exportSaved()
        elseif action == 'assets' then
            if (not s.costs or s.costs[3]) and not s.importing then refreshAssets() end
            s.assets,s.sceneAngle,s.sceneZoom,s.focus,s.message=true,s.angle,s.zoom,'sceneBack',''
            s.angle,s.zoom=0,1.3
        elseif action == 'examples' then
            s.example,s.panel,s.focus,s.message = 1,'examples','example:'..examples[1].name,''
        elseif action == 'test' then
            s.panel,s.request,s.focus,s.message='test','reload','reload',''
        elseif action == 'source' then s.request,s.message='source',''
        elseif action == 'endTest' then s.request='endTest'
        elseif action == 'run' then s.mode,s.request='run','run'
        elseif action == 'tree' then hidden = not hidden
        elseif action == 'high' then s.high = not s.high
        elseif action == 'orbit' then s.angle += 0.25
        elseif action == 'in' and s.zoom > 0.5 then s.zoom *= 0.8
        elseif action == 'out' and s.zoom < 500 then s.zoom *= 1.25
        elseif action == 'save' then
            if s.importing then s.message='Wait for Refresh or cancel it.'
            else
                s.request,s.saving,s.message,s.focus='save',doc.revision,'Saving... Esc to cancel','cancelSave'
            end
        elseif action == 'undo' or action == 'redo' then change(action)
        elseif action == 'scene' or action == 'place' then
            edit = {create=action,key=action == 'scene' and 'Scene ID' or 'Instance ID',text=''}
            s.message = ''
        elseif action and controls[action] then edit = controls[action] edit.text = '' s.message = ''
        elseif action and doc then
            local id = action:match('^node:(.+)$') or action:match('^point:(.+)$')
            if id then s.selected = id end
        end
        return rows
    end
end
