# LibreOffice mapping

Reference: tag `libreoffice-26.8.3.1`, commit
`861effc5289d539f15c4c18d1ba8579ffd78728b`. Lines count `.cxx` and `.hxx` files
without tests.

## Modules

| LibreOffice | Lines | Role | Foliarch |
|---|---|---|---|
| `sw/source/writerfilter` | 71,244 | DOCX and RTF import | `foliarch-ooxml` (DOCX), `foliarch-rtf` |
| `sw` | 1,027,156 | Writer: model, layout, UI | `foliarch-core::word`, `foliarch-layout` |
| `sw/source/filter/ww8` | 104,284 | DOC import and export | `foliarch-doc` (import) |
| `oox` | 113,989 | DrawingML, PPTX | `foliarch-ooxml::pptx`, `foliarch-ooxml::docx::{drawing, geometry, color, plain_text, drawing_table}` |
| `vcl` | 548,644 | Fonts, drawing, PDF export | `foliarch-layout::fonts`, `foliarch-pdf`; crates for the rest |
| `emfio` | 9,500 | EMF and WMF import | `foliarch-image::metafile`, also for the metafiles of `vcl` |
| `editeng` | 84,025 | Text attributes, text in shapes | `foliarch-core::word` |
| `sot` | 12,684 | OLE storage | crate `cfb`, for detection |
| `filter` | 66,210 | Filter registry, assorted filters | `foliarch::format` |
| `sc` | 833,612 | Calc: XLSX, XLSB and XLS import, calculation, layout, UI | `foliarch-ooxml::xlsx`, `foliarch-xls`, `foliarch-csv`, `foliarch-core::sheet`, `foliarch-layout::sheet`; about 460 functions in `foliarch-calc` |
| `sd` | 298,060 | Impress and Draw | `foliarch-ppt`, `foliarch-core::slide`, `foliarch-layout::slide` |
| `xmloff` | 185,398 | ODF | `foliarch-odf`: texts, spreadsheets, presentations, drawings, shapes, charts |
| `starmath` | | Equations | `foliarch-core::math`, `foliarch-ooxml::docx::math`, `foliarch-layout::math` |
| `chart2` | | Charts | `foliarch-core::chart`, `foliarch-ooxml::docx::chart`, `foliarch-layout::chart` |

## Filters

LibreOffice defines 294 filters for 188 file types. 197 can import and 138 can
export; 65 of them do both. By document type: 48 text, 50 spreadsheet,
35 presentation, 62 drawing, 29 web, master document, formula, chart and
database, and 70 without a document service, mostly images.

Foliarch replaces the import filters of the DOCX, DOC, XLSX, XLSB, XLS, PPTX, PPT, ODT, ODS, ODP,
ODG and RTF families and three filters for export (PDF from Writer, Calc, Impress and Draw), and parts of the plain text export.

Many import filters for old formats are wrappers in `writerperfect` around
separate C++ libraries, such as `libmwaw`, `libwps`, `libvisio`, `libcdr`,
`libmspub`, `libwpd`, `libetonyek` and `libpagemaker`. Replacing them means
porting those libraries, not LibreOffice.

## Origin of the rules

All paths are below the LibreOffice source, all rules are under the MPL 2.0.

| Rule | LibreOffice | Foliarch |
|---|---|---|
| Ascent, descent and line gap | `vcl/source/font/fontmetric.cxx`, `FontMetricData::ImplCalcLineSpacing` | `fonts.rs` |
| Font substitutes | `officecfg/registry/data/org/openoffice/VCL.xcu`, reduced | `fonts.rs` |
| Fonts inside documents | `sw/source/writerfilter/dmapper/FontTable.cxx`, `EmbeddedFontHandler` | `tables.rs`, `fonts.rs` |
| Line height, proportional spacing | `sw/source/core/text/itrform2.cxx`, `SwTextFormatter::CalcRealHeight`; `porlay.cxx`, `SwLineLayout::CalcLine` | `lines.rs` |
| Higher lines for East Asian fonts | `itrform2.cxx`, `SwTextFormatter::CalcAscent` | `fonts.rs` |
| Words divided at line ends | `sw/source/core/text/guess.cxx`, `SwTextGuess::Guess` | `lines.rs` |
| Divided words at the end of a page | `sw/source/core/text/widorp.cxx`, `WidowsAndOrphans::FindWidows`; `sw/source/writerfilter/dmapper/SettingsTable.cxx` | `pages.rs` |
| Ruby, its place and its fields | `sw/source/core/text/pormulti.cxx`, `SwRubyPortion`; `DomainMapper_Impl::handleRubyEQField` | `ruby.rs` |
| Lines on the document grid | `itrform2.cxx`, `SwTextFormatter::CalcRealHeight` | `lines.rs` |
| Line break between a quotation mark and a bracket, in workbooks and presentations | `i18npool/source/breakiterator/data/line.txt` | `shape.rs` |
| Korean words stay whole | `i18npool/source/breakiterator/breakiterator_cjk.cxx`, `BreakIterator_CJK::getLineBreak` | `shape.rs` |
| Punctuation past the end of a line | the same class; `i18npool/source/localedata/data/`, `LineBreakHangingCharacters`; `guess.cxx` | `lines.rs`, `shape.rs` |
| Space between East Asian characters in justified lines | `portxt.cxx`, `lcl_AddSpace` | `shape.rs` |
| Space between East Asian characters and letters | `itrform2.cxx`, `SwTextFormatter::BuildPortions` | `shape.rs` |
| Character grid | `sw/source/core/txtnode/justify.cxx`, `SnapToGrid`, `SnapToGridEdge` | `shape.rs` |
| Fonts of characters that scripts share | `sw/source/writerfilter/dmapper/DomainMapper.cxx`, `w:hint`; `sw/source/core/text/porlay.cxx`, `GreedyScriptChangeScanner` | `shape.rs` |
| Tab stops, tabs past the margin | `sw/source/core/text/txttab.cxx`, `SwTextFormatter::NewTabPortion` | `lines.rs` |
| Tabs across floating objects, stops at the edge of the column | the same file, `SwTabPortion::PreFormat`, `PostFormat` | `lines.rs` |
| Links in a table of contents | `sw/source/writerfilter/dmapper/DomainMapper.cxx`, `LN_EG_RPrBase_rStyle` with `IsInTOC` | `body.rs` |
| Decimal tabs without a tab character in cells | the same file, `SwAutoTabDecimalPortion` | `lines.rs` |
| Narrower spaces in justified lines | `sw/source/core/text/portxt.cxx`, `SwTextPortion::Format_` | `lines.rs` |
| Line breaks that clear floating objects | `sw/source/core/text/txtfly.cxx`, `SwTextFly::GetMaxBottom` | `lines.rs` |
| Text on both sides of an object, least room | the same file, `SwTextFly::GetSurroundForTextWrap`; `itrform2.cxx`, `SwTextFormatter::CalcFlyWidth` | `lines.rs` |
| Text along the outline of an object | the same file, `SwContourCache::ContourRect` | `lines.rs` |
| Floating tables in cells and next to each other | `sw/source/writerfilter/dmapper/DomainMapperTableHandler.cxx`, `endTable`; `sw/source/core/objectpositioning/tocntntanchoredobjectposition.cxx`, `CalcOverlap`; `anchoredobjectposition.cxx` | `drawing.rs`, `table.rs` |
| Objects that move the text above their anchor | `sw/source/core/text/txtfly.cxx`, `SwTextFly::InitAnchoredObjList`, `GetTop` | `pages/replay.rs` |
| Objects behind text that goes around them | `sw/source/writerfilter/dmapper/GraphicImport.cxx`, `m_bOpaque` | `drawing.rs` |
| Tables beside and below floating objects | `sw/source/core/layout/tabfrm.cxx`, `SwTabFrame::CalcFlyOffsets` | `table.rs` |
| Space around objects, objects on their side | `sw/source/writerfilter/dmapper/GraphicImport.cxx`, `lcl_doMSOWidthHeightSwap` | `drawing.rs` |
| Preset shapes | `oox/source/drawingml/customshapes/presetShapeDefinitions.xml`, packed by `tools/presets.py` | `presets.txt` |
| Outlines that text is bent to | `oox/source/export/presetTextWarpDefinitions.xml`, packed by `tools/presets.py` | `presets.txt` |
| WordArt | `svx/source/customshapes/EnhancedCustomShapeFontWork.cxx`; `oox/source/shape/WpsContext.cxx`, `onEndElement`; `oox/source/vml/vmlformatting.cxx`, `TextpathModel` | `warp.rs`, `foliarch-ooxml`: `drawing.rs` |
| Round and square ends of dashes | `oox/source/drawingml/lineproperties.cxx`, `LineProperties::pushToPropMap` | `foliarch-core`: `drawing.rs` |
| Arcs of shapes, lighter and darker faces | `svx/source/customshapes/EnhancedCustomShape2d.cxx` | `geometry.rs` |
| Gradients of VML | `oox/source/vml/vmlformatting.cxx`, `FillModel::pushToPropMap` | `paint.rs` |
| Tiled and cropped picture fills, theme gradients | `oox/source/drawingml/fillproperties.cxx`, `FillProperties::pushToPropMap` | `paint.rs` |
| Image effects | the same file, `GraphicProperties::pushToPropMap`; `vcl/source/bitmap/bitmap.cxx`, `Bitmap::Adjust`; `Color::GetLuminance` | `effects.rs`, `foliarch-image`: `recolor.rs` |
| Shadows and glows | `drawinglayer/source/primitive2d/glowprimitive2d.cxx`, `shadowprimitive2d.cxx`, `GlowSoftEgdeShadowTools.cxx` | `halo.rs` |
| When a page background shows | `sw/source/writerfilter/dmapper/DomainMapper.cxx`, `SettingsTable.cxx` | `paint.rs`, `tables.rs` |
| Number formats of fields | `DomainMapper_Impl.cxx`, `lcl_ParseNumberingType` | `body.rs` |
| Arrowheads | `oox/source/drawingml/lineproperties.cxx`, `lclPushMarkerProperties` | `line_ends.rs` |
| Defaults of charts | `oox/source/drawingml/chart/`, files named in the comments | `chart.rs` in `foliarch-ooxml` |
| 3D charts: proportions, angles, light | `chart2/source/view/diagram/VDiagram.cxx`, `adjustAspectRatio3d`; `chart2/source/tools/ThreeDHelper.cxx`; `chart2/source/view/charttypes/BarChart.cxx`, `getPreferredDiagramAspectRatio` | `scene.rs`, `solid.rs` |
| Labels in and around 3D pies, pies with a second plot | `chart2/source/view/charttypes/PieChart.cxx`, `performLabelBestFitInnerPlacement`, `leftConnEndpoints` | `polar.rs` |
| Data tables of charts | `chart2/source/view/main/DataTableView.cxx` | `table.rs` in `chart/` |
| Trend lines and their equations | `chart2/source/tools/*RegressionCurveCalculator.cxx`; `chart2/source/view/charttypes/VSeriesPlotter.cxx`, `createRegressionCurveEquationShapes` | `curve.rs`, `plot.rs` |
| Changes of theme colours | `oox/source/drawingml/color.cxx`, `Color::getColor` | `color.rs` |
| Automatic text colour | `tools/source/generic/color.cxx`, `Color::IsDark`; `svx/source/sdr/attribute/sdrallfillattributeshelper.cxx`, `getAverageColor` | `lines.rs`, `foliarch-core`: `drawing.rs` |
| Transparent letters | `sw/source/writerfilter/dmapper/DomainMapper.cxx`, `LN_textFill_textFill` | `props.rs`, `lines.rs` |
| Emphasis marks | `vcl/source/font/EmphasisMark.cxx`; `vcl/source/outdev/font.cxx`, `ImplDrawEmphasisMarks` | `emphasis.rs` |
| Superscript size | `include/editeng/escapementitem.hxx`, `DFLT_ESC_PROP` | `shape.rs` |
| Space between paragraphs | `sw/source/core/layout/flowfrm.cxx`, `SwFlowFrame::CalcUpperSpace`, `lcl_PartiallyCollapseUpper` | `flow.rs` |
| Space at the top of a page | `sw/source/core/layout/calcmove.cxx`, `SwFrame::IsCollapseUpper` | `pages.rs` |
| Paragraphs with page breaks | `sw/source/writerfilter/dmapper/DomainMapper_Impl.cxx` | `flow.rs` |
| Last line break of a section, a page break alone in a paragraph | `sw/source/writerfilter/dmapper/DomainMapper.cxx`, `lcl_utext` | `body.rs`, `flow.rs` |
| Header rows that do not repeat | `DomainMapperTableManager.cxx`, `HEADER_ROW_LIMIT_FOR_MSO_WORKAROUND`; `sw/source/core/layout/tabfrm.cxx`, `SwTabFrame::Split` | `table.rs` |
| Table position, padding, row height | `sw/source/writerfilter/dmapper/DomainMapperTableHandler.cxx`; `sw/source/core/layout/tabfrm.cxx` | `table.rs` |
| Conditional table styles | `DomainMapperTableHandler.cxx`, `endTableGetCellProperties` | `table.rs` |
| Table style against default paragraph style | `DomainMapperTableHandler.cxx`, `ApplyParagraphPropertiesFromTableStyle` | `flow.rs` |
| Border widths, shades and dashes | `editeng/source/items/borderline.cxx`, `ConvertBorderWidthFromWord`; `svtools/source/control/ctrlbox.cxx` | `props.rs`, `borders.rs` |
| Text on the top, middle or bottom of lines | `sw/source/core/text/itrtxt.cxx`, `SwTextIter::AdjustBaseLine` | `lines.rs` |
| Text frame defaults | `DomainMapper_Impl.cxx`, `MakeFrameProperties` | `body.rs` |
| Floating tables across pages | `sw/source/core/layout/flycnt.cxx`, `SwFlyAtContentFrame`; `fly.cxx`, `GetFlyAnchorBottom`; `tabfrm.cxx`, `SwTabFrame::Split` | `pages.rs`, `table.rs` |
| Borders of text frames | `DomainMapper_Impl.cxx`, `lcl_MoveBorderPropertiesToFrame` | `drawing.rs` |
| Picture bullets | `NumberingManager.cxx`, `ListsManager::lcl_sprm` | `body.rs` |
| Look of tracked changes | `sw/source/uibase/config/modcfg.cxx`; `sw/source/uibase/app/swmodul1.cxx`, `lcl_GetAuthorColor`; `sw/source/core/text/redlnitr.cxx`, `SwRedlineItr::Seek` | `changes.rs` in `foliarch-layout` |
| Bars beside changed lines | `sw/source/core/text/frmpaint.cxx`, `SwExtraPainter` | `changes.rs`, `flow.rs` |
| Old and new numbers of list items | `sw/source/core/txtnode/ndtxt.cxx`, `SwTextNode::AddToList`; `sw/source/core/text/txtfld.cxx`, `NewNumberPortion` | `numbering.rs` |
| Changed rows and cells | `sw/source/core/table/swtable.cxx`, `UpdateTextChangesOnly`; `sw/source/core/layout/paintfrm.cxx` | `changes.rs` in `foliarch-ooxml`, `table.rs` |
| When a document hides its changes | `sw/source/writerfilter/dmapper/SettingsTable.cxx`, `ApplyProperties` | `tables.rs` |
| Column widths | `sw/source/writerfilter/dmapper/PropertyMap.cxx`, `ApplyColumnProperties` | `body.rs` |
| Space and line above footnotes | `sw/source/core/layout/ftnfrm.cxx`, `SwFootnoteContFrame` | `pages.rs` |
| Height of headers and footers | `PropertyMap.cxx`, `PrepareHeaderFooterProperties` | `pages.rs` |
| EMF records | `emfio/source/reader/emfreader.cxx`, `EmfReader::ReadEnhWMF` | `foliarch-image`: `emf.rs` |
| WMF records, size of a WMF file | `emfio/source/reader/wmfreader.cxx`, `WmfReader::ReadHeader`, `GetPlaceableBound` | `wmf.rs` |
| Mapping, fonts, masks of bitmaps | `emfio/source/reader/mtftools.cxx`, `MtfTools::ImplMap`, `DrawText`, `ResolveBitmapActions` | `gdi.rs`, `text.rs` |
| EMF+ records, gradients along outlines | `drawinglayer/source/tools/emfphelperdata.cxx`, `EmfPlusHelperData` | `emfplus.rs`, `gradient.rs` |
| EMF+ dashes and line ends | `drawinglayer/source/tools/emfppen.cxx`, `EMFPPen::GetStrokeAttribute`; `EmfPlusHelperData::CreateLineEnd` | `pen.rs`, `objects.rs` |
| Order of drawing on a sheet, place on the page | `sc/source/ui/view/printfun.cxx`, `ScPrintFunc::PrintPage`, `PrintArea` | `sheet.rs` |
| Paragraphs, frames and right-to-left sides of DOC files | MS-DOC; `sw/source/filter/ww8/ww8par6.cxx`, `SwWW8ImplReader::Read_LR`, `WW8FlyPara` | `foliarch-doc`: `format.rs`, `grid.rs` |
| Tables of DOC files, their edges and merged cells | MS-DOC; `ww8par2.cxx`, `WW8TabDesc`, `WW8TabBandDesc` | `foliarch-doc`: `table.rs`, `grid.rs` |
| Settings of DOC files | MS-DOC; `ww8scan.cxx`, `WW8Dop` | `foliarch-doc`: `settings.rs` |
| Kinds of fields by number | `ww8/fields.cxx`, `GetEnglishFieldName`; checked with the fields in the files of both corpora | `foliarch-doc`: `body.rs` |
| Shapes of DOC, XLS and PPT files, their fills, lines and colours | MS-ODRAW; `filter/source/msfilter/msdffimp.cxx`, `MSO_CLR_ToColor`; `ww8graf.cxx` | `foliarch-art`; `foliarch-doc`: `shape.rs` |
| Shared formulas, stored results, settings of sheets in XLS files | MS-XLS; `sc/source/filter/excel/impop.cxx`, `excform8.cxx`, `xiview.cxx` | `foliarch-xls`: `formula.rs`, `sheet.rs` |
| Records of XLSB files | MS-XLSB; numbers of records in `sc/source/filter/inc/biffhelper.hxx` | `foliarch-ooxml`: `xlsx/binary.rs`, `xlsx/binary/` |
| Page setup of XLS files | `sc/source/filter/excel/xipage.cxx` | `foliarch-xls`: `page.rs` |
| Objects and form controls of XLS files | `sc/source/filter/excel/xiescher.cxx` | `foliarch-xls`: `object.rs` |
| Charts of XLS files and their automatic colours and lines | `sc/source/filter/excel/xichart.cxx`, `xlchart.cxx` | `foliarch-xls`: `chart.rs`, `chart/axis.rs`, `chart/series.rs` |
| Printed area, scale, pages without content | the same file, `AdjustPrintArea`, `CalcZoom`, `PrintPageRanges::calculate`; `sc/source/core/data/table1.cxx`, `ScTable::GetPrintArea` | `sheet/paging.rs` |
| Page breaks of sheets | `sc/source/core/data/table5.cxx`, `ScTable::UpdatePageBreaks` | `sheet/paging.rs` |
| Height of rows | `sc/source/core/data/column2.cxx`, `ScColumn::GetOptimalHeight`, `GetNeededSize` | `sheet/grid.rs` |
| Text in cells: alignment, overflow, shrinking, `###` | `sc/source/ui/view/output2.cxx`, `ScOutputData::LayoutStringsImpl`, `GetOutputArea`, `DrawRotated` | `sheet/cell.rs` |
| Colour scales, data bars, icons | `sc/source/core/data/colorscale.cxx` | `sheet/look.rs` |
| Fields and quotes of CSV files | `sc/source/ui/docshell/impex.cxx`, `ScImportExport::ScanNextFieldFromString`, `ReadCsvLine` | `foliarch-csv`: `fields.rs` |
| Separator of CSV files | `sfx2/source/doc/objstor.cxx`, `SfxObjectShell::DetectCsvSeparators` | `fields.rs` |
| Page of a new sheet | `sc/source/core/data/stlpool.cxx`, `ScStyleSheetPool::CreateStandardStyles` | `foliarch-csv`: `lib.rs` |
| Width of columns that fit their text | `sc/source/core/data/column2.cxx`, `ScColumn::GetOptimalColWidth`; `sc/source/ui/docshell/docsh.cxx`, `ConvertFrom` | `sheet/grid.rs` |
| Styles, colours and number formats of workbooks | `sc/source/filter/oox/stylesbuffer.cxx`, `numberformatsbuffer.cxx` | `xlsx/styles.rs`, `excel.rs` in `foliarch-core` |
| Cells, rows and columns of OpenDocument | `sc/source/filter/xml/xmlcelli.cxx`, `ScXMLTableRowCellContext`; `xmlrowi.cxx`, `xmlcoli.cxx` | `foliarch-odf`: `sheet.rs` |
| Rows that keep their stored height | `sc/source/core/data/table2.cxx`, `ScTable::SetRowHeightRange`, `lcl_pixelSizeChanged` | `sheet/grid.rs` |
| Styles of cells without a parent | `sc/source/core/data/stlsheet.cxx`, `ScStyleSheet::SetParent` | `foliarch-odf`: `style.rs` |
| Data styles | `xmloff/source/style/xmlnumfi.cxx`; names and orders of dates by `tools/locales.py` | `number.rs`; `foliarch-calc`: `locales.txt` |
| Shapes on sheets, place by their cells | `sc/source/filter/xml/XMLTableShapeImportHelper.cxx`; `sc/source/core/data/drwlayer.cxx`, `ScDrawLayer::RecalcPos` | `object.rs` |
| Outlines of shapes and their formulas | OpenDocument 1.3 Part 3, 19.145 and 19.171; `svx/source/customshapes/EnhancedCustomShape2d.cxx` | `geometry.rs` |
| Charts of OpenDocument, their defaults | `xmloff/source/chart/SchXMLPlotAreaContext.cxx`, `SchXMLSeries2Context.cxx`, `SchXMLChartContext.cxx`; `chart2/source/model/main` | `chart.rs`, `chart/series.rs` |
| Paragraphs, lists and tracked changes of ODT files | `xmloff/source/text/txtparai.cxx`, `txtimp.cxx`, `XMLTextImportHelper::SetStyleAndAttrs`; `XMLTextListBlockContext.cxx` | `body.rs`, `paragraph.rs`, `list.rs` |
| What old versions of Writer did | `sw/source/filter/xml/xmlimp.cxx`, `SwXMLImport::SetConfigurationSettings` | `document.rs` |
| Space at the top of pages, leading of fonts | `sw/source/core/layout/flowfrm.cxx`, `SwFlowFrame::CalcUpperSpace`, `HasParaSpaceAtPages`; `sw/source/core/txtnode/fntcache.cxx`, `SwFntObj::GetFontLeading` | `flow.rs`, `lines.rs` |
| Objects on slides that name no style | `sd/source/core/stlpool.cxx`, `SdStyleSheetPool::CreateLayoutStyleSheets`; `drawdoc.cxx`, `SetDefaultStyleSheet` | `object.rs`, `slide_table.rs` |
| Dates and times on slides | `xmloff/source/draw/XMLNumberStyles.cxx`; `editeng/source/items/flditem.cxx`, `SvxDateField` | `number.rs`, `text.rs` |
| Metafiles of StarView | `vcl/source/filter/svm/SvmReader.cxx`; `dibtools.cxx` | `foliarch-image`: `metafile/svm.rs` |
| Words of RTF, their groups and code pages | Rich Text Format 1.9.1; `sw/source/writerfilter/rtftok/rtfdispatchdestination.cxx`, `rtfdispatchflag.cxx`, `rtfdispatchvalue.cxx`, `rtfcharsets.cxx` | `foliarch-rtf`: `body.rs`, `format.rs`, `font.rs` |
| Shapes of RTF files | `rtfsdrimport.cxx`, `RTFSdrImport::resolve`; names of properties in `include/svx/msdffdef.hxx` | `foliarch-rtf`: `shape.rs`, `property.rs` |
| Table styles that every workbook knows | `sc/source/filter/oox/tablestyle.cxx` and LibreOffice's list, packed by `tools/table_styles.py` | `xlsx/table_styles.txt` |
| Headers and footers of sheets | `sc/source/filter/oox/pagesettings.cxx`, `HeaderFooterParser` | `excel/header.rs` in `foliarch-core` |
| Saved versions, masters and slides of PPT files | MS-PPT 2.1.2; `filter/source/msfilter/svdfppt.cxx`, `SdrPowerPointImport`, `ImportPage` | `foliarch-ppt`: `file.rs`, `lib.rs` |
| Styles of text, lists and rulers of PPT files | MS-PPT 2.9; `svdfppt.cxx`, `PPTStyleSheet`, `PPTParagraphObj::ApplyTo`, `PPTNumberFormatCreator` | `foliarch-ppt`: `style.rs`, `text.rs` |
| Headers, footers and links of PPT files | `svdfppt.cxx`, `PPTTextObj`; `sd/source/filter/ppt/pptin.cxx` | `foliarch-ppt`: `lib.rs`, `text.rs` |
| Which placeholder an object follows | `oox/source/ppt/pptshapecontext.cxx`; `pptshape.cxx`, `PPTShape::findPlaceholder`, `addShape` | `pptx/mod.rs` |
| Bullets and sizes of paragraphs on slides | `oox/source/drawingml/textparagraph.cxx`, `TextParagraph::insertAt`; `textparagraphproperties.cxx`, `BulletList` | `plain_text.rs` |
| Line heights on slides | `editeng/source/editeng/impedit3.cxx`, `RecalcFormatterFontMetrics` | `shape.rs`, `lines.rs` |
| Distances around text that is higher than its shape, turned text | `oox/source/drawingml/textbodyproperties.cxx`, `pushTextDistances` | `drawing.rs` in both crates |
| SmartArt without a stored drawing | ECMA-376 Part 1, 21.4, and drawings by Office; compared with `oox/source/drawingml/diagram/diagramlayoutatoms.cxx`, `AlgAtom::layoutShape` | `diagram.rs` and `diagram/` in `foliarch-ooxml` and `foliarch-layout` |
| Table styles that every presentation knows | `oox/source/drawingml/table/predefined-table-styles.cxx`, packed by `tools/drawing_table_styles.py` | `drawing_table_styles.txt` |
| Dimension lines | `svx/source/svdraw/svdomeas.cxx`; `svx/source/sdr/primitive2d/sdrmeasureprimitive2d.cxx` | `measure.rs` |
| Ways of connectors | `svx/source/svdraw/svdoedge.cxx`, `SdrEdgeObj::ImpCalcEdgeTrack` | `connector.rs` |
| Marks at the ends of lines in OpenDocument | `basegfx/source/polygon/b2dlinegeometry.cxx`, `createAreaGeometryForLineStartEnd`; `drawinglayer/source/primitive2d/polygonprimitive2d.cxx`, `PolygonStrokeArrowPrimitive2D` | `marker.rs` |
| Gradients around a point | `basegfx/source/tools/gradienttools.cxx`; `drawinglayer/source/texture/texture.cxx` | `graphic.rs`; `foliarch-pdf`: `lib.rs` |
| Hatches | `drawinglayer/source/texture/texture.cxx`, `GeoTexSvxHatch` | `foliarch-pdf`: `lib.rs` |
| Dashes of OpenDocument | `svx/source/xoutdev/xattr.cxx`, `XDash::CreateDotDashArray` | `graphic.rs` |

Text wrap, column balancing, page breaking and row splitting are Foliarch's own
algorithms. Their results were compared with LibreOffice.

## Where Foliarch differs on purpose

Word documents follow Word where PDF files that Word wrote show other rules than
LibreOffice's. The rules marked with W come from the notes and the code of
[WordCraft](https://github.com/storytold/wordcraft) (`docs/layout-parity.md`),
whose authors measured them in Word; the others were read off the same PDF files.
[BENCHMARKS.md](BENCHMARKS.md) shows their effect. Workbooks and presentations
keep the rules of LibreOffice for lines (`Settings::word_lines`).

- Justified lines, since Word 2013: one more word fits if the spaces give up at most
  a quarter of their width and the word with its space is at most
  0.3337 + 0.215/n of its width too wide, where n is the number of spaces (W).
- No-break spaces keep their width in justified lines.
- Multiple line spacing is not rounded to percent. Below single spacing, the part
  above the baseline shrinks in proportion.
- Raised and lowered text takes its room along, so a line only grows if it has
  other text too (W).
- The label of a list item raises its line but never lowers the next one (W).
- Lines in Symbol and Wingdings have the height of these fonts, not of the
  substitute (W).
- Lines break after spaces and hyphens, but not at slashes or inside addresses,
  and not before an opening bracket that follows a letter (W).
- Cells have side margins only if the document has a default table style. Up to Word
  2010, the text of a table and not its border is aligned with the margin (W).
- Rows keep their least height in one piece. Since Word 2013, and in floating
  tables, paragraphs in cells avoid widows and orphans.
- With `w:hideMark`, the last empty line of a cell takes no room (W).
- Since Word 2013, the empty paragraph that ends a section below a table keeps its
  line if the next section is on the same page.
- A document without a part for styles has those of Word 2024: Aptos 12 with 8
  points below. One with styles but without defaults has Times New Roman 10.
- In tables with a style, the size of the Normal style (11 or 12 points) yields only
  to a size that the table style or the defaults of the document declare.

Other differences:

- Missing fonts: [ADR 3](docs/adr/0003-substitute-fonts-by-metrics.md).
  Without Aptos, text is in Liberation Sans, which is as wide on average, and that
  in Aptos Display in Carlito.
- The space around a hidden paragraph counts once.
- Triple, thin-thick-thin and wavy borders have all their lines. LibreOffice
  draws two lines or a straight one, which are narrower.
- In tables on a page with a document grid, line spacing applies. LibreOffice
  ignores it there.
- `w:wordWrap` off divides words of any script at line ends, as in Word.
  LibreOffice ignores it.
- `w:overflowPunct`, `w:autoSpaceDE` and `w:autoSpaceDN` turn their rules off, as
  in Word. LibreOffice reads the first one the other way round and ignores the
  others.
- Spaces keep the font of the text around them where the file asks for the East
  Asian font (`w:hint`), as in Word.
- Tabs to the edges and the middle of the column (`w:ptab`) go there, as in
  Word. LibreOffice treats them as ordinary tabs, or as line breaks.
- If an object with a place of its own on the page moves the text above so far
  that its anchor no longer fits, the page ends before the anchor, as in Word.
  LibreOffice may put the text after the anchor above the object.
- Embedded documents (`w:altChunk`) get the page of the text around them, and
  lists, notes and styles of their own.
- A continuous section with other margins uses them. LibreOffice keeps the
  margins of the page (`endingSectionProps`).
- Diagonal cell borders and the vertical alignment of sections are applied.
  LibreOffice ignores both.
- Line numbers follow the settings of each section. LibreOffice has one setting
  for the whole document.
- In a right-to-left table, paragraphs without a direction of their own stay
  left-to-right, as in Word. LibreOffice turns them with the table.
- Every deleted object is crossed out, shapes too. LibreOffice crosses out
  pictures only.
- Colours of authors start with the first in each document. LibreOffice goes on
  counting while it converts several documents in one process.
- Metafiles: bitmaps have the size in the record; LibreOffice adds a pixel.
  Pattern brushes have pixels of 1/96 inch. The regions of `FillRgn` have no
  outline. Bitmaps for `AlphaBlend` keep their transparency.
- Bent text (WordArt) is bold or italic where VML asks for it, its lines are
  centred unless the file says otherwise, and shadows of VML shapes show. Shapes
  of any form bend their text and keep their own fill and line. LibreOffice does
  none of this, and it makes VML shapes without `trim` as high as their text.
- Pattern fills repeat Office's squares of 8 by 8 pixels. LibreOffice hatches
  lines instead.
- Charts have shadows and glows, which LibreOffice never draws. Without own
  effects, points have those of the theme that ECMA-376 lists for the style of
  the chart (`ST_Style`, tables 4 and 5). As in Excel, the shadow of a bar falls
  neither on other bars nor beyond the axes, and keys of legends have none; the
  picture of the example for bar charts in the documentation of openpyxl shows
  this.
- Shadows lean by `kx` and `ky`, or by the matrix of a VML shadow. LibreOffice
  ignores both.
- A glow reaches as far as its radius. LibreOffice draws a second one around
  the first on shapes of its own.
- `grayscale` on VML images applies, and `ArabicDash` page numbers have dashes
  (`- 2 -`). LibreOffice ignores both.
- Characters of symbol fonts are public Unicode characters, also when text is
  extracted. LibreOffice keeps their private codes.
- A font file inside a document is used only if all its glyphs can be copied
  into a PDF. A damaged one is reported and replaced.
- 3D charts consist of polygons that are drawn from the back to the front.
  LibreOffice draws an image of 300 dpi.
- The data table of a chart that combines bars and lines has all series in one
  table. LibreOffice draws a table for each type on top of the others.
- Numbers in the equation of a trend line have up to 12 digits. LibreOffice
  shows 15, of which the last can be errors of rounding.
- Of the charts that came with Office 2016, LibreOffice draws only the
  histogram. Foliarch draws all but maps (`docx/chart/extended.rs`). Their shape
  comes from the pictures in Microsoft's help, and their numbers from these
  sources:
  - Bins are 3.5 standard deviations by the cube root of the number of values
    wide, rounded to two digits. The first has both its ends, the others only
    the upper one. This gives the bins that Excel 16 shows for the data on
    <https://kire-kara.com/2026/11/06/excel-histogram-how-to/>. LibreOffice
    does not round them.
  - Quartiles are those of the functions `QUARTILE.EXC` and `QUARTILE.INC`.
  - Rectangles of a treemap are within 4 pixels of those in Microsoft's picture.
  - The schema gives no defaults for some options. Foliarch then shows no parent
    names in a treemap, and exclusive quartiles, mean markers and outliers in a
    box plot.

In workbooks:

- Cells show the results that the file stores. LibreOffice calculates some
  formulas again, so that forecasts and cells with an error can differ.
- Pivot tables show the cells that the file stores. LibreOffice builds them anew
  and changes their labels, their borders and sometimes their number of rows.
- Pivot tables have the style that the file names. LibreOffice has no such
  styles. The regions and their order come from ECMA-376 Part 1, 18.8.40 and
  18.8.41 (`xlsx/pivot.rs`), the 84 styles from its presetTableStyles.xml, packed
  by `tools/pivot_styles.py` (`xlsx/pivot_styles.txt`).
- If several conditions hold, each property comes from the most important one
  that has it, as in Excel. LibreOffice takes everything from the first
  one of a range.
- Errors and truth values are centred, as in Excel. LibreOffice aligns them at
  the right.
- The bar of a data bar is as high as the merged cell that it is in. LibreOffice
  draws it in the first row only.
- Sheets that are charts are printed on a page of their own, as in Excel.
  LibreOffice prints an empty page.
- A sheet that has to shrink below 10 percent is divided for the scale that it
  gets. LibreOffice divides it for a larger one and prints more pages.
- Hidden shapes do not make pages. LibreOffice prints empty ones.
- Form controls have a plain style. The lines of sparklines have the width that
  the file asks for, which LibreOffice draws much thinner.
- A workbook without styles has the font Calibri of 11 points, as in Excel.
- Dates before March 1900 are those of Excel, which has a 29 February 1900 and calls
  day 0 the 0 January. A 0 in the format of a date shows `1/0/1900`, in LibreOffice
  `12/30/1899`.
- Buddhist and Japanese years follow the code (`bbbb`, `[$-411]e`). LibreOffice shows
  the letters or the year of another calendar.
- XLSB files show colour scales, data bars, icons, sparklines and the styles of tables.
  LibreOffice leaves them out.

In OpenDocument spreadsheets:

- LibreOffice is the reference, as most of these files come from it. Rules that
  XLSX files take from Excel, such as centred errors, do not apply.
- Cells show the results that the file stores. LibreOffice calculates some formulas
  again, such as references to other files that it cannot find.
- Form controls have the plain style of those in workbooks.
- Date styles without a language keep the order of their parts.
- A formula that `foliarch-calc` does not know leaves a cell without a stored result
  empty, which is reported.

In OpenDocument texts and presentations:

- LibreOffice is the reference, as most of these files come from it.
- Pictures and embedded documents that a file only names are not fetched. They are reported.

In OpenDocument drawings:

- Layers for the printer only are printed. `soffice --convert-to pdf` leaves them out.
- Lines without a width are as thin as the printer allows. LibreOffice makes them 0.1 pt wide.

In RTF files:

- Word is the reference where its rules are known from DOC and DOCX files, such as the space
  between paragraphs and the edges of tables.
- Equations are drawn from their markup, not from the picture beside them.

In presentations:

- Shrunk text has the share of its size that the file stores, in whole points, as
  pictures of PowerPoint in LibreOffice's `TextFittingComparisonWithMSO` tests
  show. LibreOffice fits the text anew.
- `lnSpcReduction` is subtracted from the line spacing. LibreOffice multiplies.
- The table styles that files only name are those that PowerPoint writes when it
  stores them. LibreOffice builds some of them with other lines and fills.
- An object with an index for a missing placeholder keeps the bullets of the
  master.
- SmartArt without a stored drawing is arranged as in the drawings that Office
  stores in other files: all texts of a kind have one size, rows shrink and
  break as there, and branches of trees move together. LibreOffice shares some of
  the rules, but takes other sizes and leaves shapes out.
- Fonts of a symbol run (`a:sym`) apply to its private characters.
- Form controls show the picture that PowerPoint stored.
- Shapes of PPT files do not take the default properties of the document, which are for
  shapes that are drawn later.

In CSV files:

- Values stay as written. Calc and Excel turn them into numbers of one language,
  so that `1.50` becomes `1.5`, `007` becomes `7` and, in a file from Spain or
  Germany, `1.000` becomes `1`. Foliarch only puts them at the right. This
  includes numbers with a decimal comma or groups of digits, and ISO dates.
- Formulas are shown as text and reported. Calc calculates them.
- The separator is searched for. `soffice --convert-to pdf` takes a comma unless
  options ask for `DETECT`. Unlike `DETECT`, Foliarch takes one character, never a
  space, colon or slash, and prefers a semicolon to an equally regular comma.
- A line `sep=;` is left out, as in Excel.
- A column gets wider if the text with the most letters is not the widest, and a
  row with several lines gets higher. In Calc, texts can cover each other.

Display units of chart axes are ignored, as in LibreOffice. Foliarch reports it.
